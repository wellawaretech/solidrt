//! An SSH server in this process, for tests: russh's own server on a thread
//! and a runtime of its own, so a test thread that blocks does not stop it.
//!
//! It listens on loopback, takes the logins its options describe, runs the
//! programs of `test_program`, connects a client to any address, and keeps a
//! record of what it saw. Its public interface holds no russh type, as
//! `forge::ssh` itself.

use std::borrow::Cow;
use std::collections::HashMap;
use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll};
use std::thread::JoinHandle;
use std::time::Duration;

use russh::keys::{decode_secret_key, Algorithm};
use russh::server::{self, Msg, PublicKeyOffer, Response, VerifiedPublicKey};
use russh::{kex, Channel, ChannelId, ChannelOpenFailure, Disconnect, MethodKind, MethodSet, Pty, Sig};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{oneshot, watch};

use super::algorithms::{AlgorithmChoice, Algorithms};
use super::channel::signal_name;
use super::keys::{generate_key, HostKey, KeyType};
use super::test_program::{dies_after, pattern, Program, Told, STDERR};
use super::{SSH_MAX_PACKET_BYTES, SSH_WINDOW_BYTES};
use crate::value::Value;

/// What the server is.
pub struct ServerOptions {
  /// Private keys without a passphrase, in any format `parse_private_key`
  /// reads.
  pub host_keys: Vec<String>,
  /// The logins it takes: one is enough, or with `every_rule` all of them,
  /// in this order.
  pub rules: Vec<LoginRule>,
  pub every_rule: bool,
  /// As a client's, and also what it says it takes for a login with a key.
  pub algorithms: AlgorithmChoice,
  /// The window of each channel.
  pub window: u32,
  pub banner: Option<String>,
  /// The variables it takes, as OpenSSH's `AcceptEnv`.
  pub env: Vec<String>,
  /// Each subsystem with its script (`test_program`).
  pub subsystems: Vec<(String, String)>,
  /// The script of a shell.
  pub shell: String,
  /// The most channels a client may have open.
  pub channels_max: usize,
  /// Bytes it sends as stderr on each connection it makes, before the data.
  pub connect_stderr: usize,
  pub fault: Option<Fault>,
}

/// More channels than a test opens.
const CHANNELS_MAX: usize = 1000;

impl Default for ServerOptions {
  fn default() -> ServerOptions {
    ServerOptions {
      host_keys: Vec::new(),
      rules: Vec::new(),
      every_rule: false,
      algorithms: AlgorithmChoice::default(),
      window: SSH_WINDOW_BYTES,
      banner: None,
      env: Vec::new(),
      subsystems: Vec::new(),
      shell: "say a shell; cat; exit 0".into(),
      channels_max: CHANNELS_MAX,
      connect_stderr: 0,
      fault: None,
    }
  }
}

/// A login the server takes, whatever the user name is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoginRule {
  None,
  Password(String),
  /// The key with this fingerprint.
  Key(String),
  /// Rounds of questions, each with the answers it wants.
  Interactive(Vec<Round>),
}

impl LoginRule {
  fn method(&self) -> MethodKind {
    match self {
      LoginRule::None => MethodKind::None,
      LoginRule::Password(_) => MethodKind::Password,
      LoginRule::Key(_) => MethodKind::PublicKey,
      LoginRule::Interactive(_) => MethodKind::KeyboardInteractive,
    }
  }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Round {
  pub name: String,
  pub instructions: String,
  /// The text of each question, and whether its answer may be seen.
  pub prompts: Vec<(String, bool)>,
  pub answers: Vec<String>,
}

/// What the server does wrong.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
  /// It says who it is, and nothing after that.
  SilentAfterVersion,
  /// It never answers a login.
  SilentAtLogin,
  /// It closes the connection when a login comes.
  HangUpAtLogin,
  /// It refuses a login and takes no other one.
  NoOtherLogin,
  /// It does not answer when a channel opens, until `TestServer::confirm`.
  SilentAtOpen,
  /// It never answers a variable, or a command.
  SilentAtEnv,
  SilentAtCommand,
  /// It closes a channel in place of starting a command.
  ClosesAtCommand,
  /// It reports the end of a program twice as soon as a channel is open.
  EndsTwiceAtOpen,
}

impl Fault {
  pub fn parse(name: &str) -> Option<Fault> {
    Some(match name {
      "silent-after-version" => Fault::SilentAfterVersion,
      "silent-at-login" => Fault::SilentAtLogin,
      "hang-up-at-login" => Fault::HangUpAtLogin,
      "no-other-login" => Fault::NoOtherLogin,
      "silent-at-open" => Fault::SilentAtOpen,
      "silent-at-env" => Fault::SilentAtEnv,
      "silent-at-command" => Fault::SilentAtCommand,
      "closes-at-command" => Fault::ClosesAtCommand,
      "ends-twice-at-open" => Fault::EndsTwiceAtOpen,
      _ => return None,
    })
  }
}

/// The kinds of channel a server can open at a client.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServerChannel {
  Session,
  Agent,
  X11,
  DirectTcp,
  DirectSocket,
  ForwardedTcp,
  ForwardedSocket,
}

/// What the server saw.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServerRecord {
  /// Connections it accepted, and how many of them are open.
  pub connections: usize,
  pub open: usize,
  /// Bytes that arrived and that went out, of all connections.
  pub received: usize,
  pub sent: usize,
  /// The method of each login request, in order: "password", "publickey
  /// rsa-sha2-512".
  pub logins: Vec<String>,
  /// Logins that passed.
  pub sessions: usize,
  /// Channels that clients opened, and those that ended for them: they closed
  /// the channel first, or killed its program.
  pub channels: usize,
  pub closed: usize,
  /// The line of each command that it ran.
  pub commands: Vec<String>,
  /// The signals that came for a channel, in order, without those for a
  /// program that a SIGKILL ended before.
  pub signals: Vec<String>,
}

/// An object with the names of the fields.
impl From<ServerRecord> for Value {
  fn from(record: ServerRecord) -> Value {
    let count = |count: usize| Value::from(count as u64);
    Value::map([
      ("connections", count(record.connections)),
      ("open", count(record.open)),
      ("received", count(record.received)),
      ("sent", count(record.sent)),
      ("logins", Value::list(record.logins)),
      ("sessions", count(record.sessions)),
      ("channels", count(record.channels)),
      ("closed", count(record.closed)),
      ("commands", Value::list(record.commands)),
      ("signals", Value::list(record.signals)),
    ])
  }
}

/// A running server. Its drop closes every connection.
pub struct TestServer {
  address: SocketAddr,
  host_keys: Vec<HostKey>,
  shared: Arc<Shared>,
  runtime: tokio::runtime::Handle,
  stop: Option<oneshot::Sender<()>>,
  thread: Option<JoinHandle<()>>,
}

struct Shared {
  config: Arc<server::Config>,
  rules: Vec<LoginRule>,
  every_rule: bool,
  banner: Option<String>,
  fault: Option<Fault>,
  record: watch::Sender<ServerRecord>,
  env: Vec<String>,
  subsystems: Vec<(String, String)>,
  shell: String,
  channels_max: usize,
  connect_stderr: usize,
  hushed: AtomicBool,
  confirms: watch::Sender<bool>,
  /// The open connections that are past the key exchange, by number.
  sessions: Mutex<HashMap<usize, server::Handle>>,
}

impl Shared {
  fn closed(&self, counted: &AtomicBool) {
    if !counted.swap(true, Ordering::Relaxed) {
      self.record.send_modify(|record| record.closed += 1);
    }
  }

  fn sessions(&self) -> MutexGuard<'_, HashMap<usize, server::Handle>> {
    self.sessions.lock().unwrap_or_else(PoisonError::into_inner)
  }
}

impl TestServer {
  /// Starts a server on a free loopback port. Without a key of its own it
  /// gets a new one.
  pub fn start(mut options: ServerOptions) -> Result<TestServer, String> {
    if options.host_keys.is_empty() {
      options.host_keys.push(generate_key(KeyType::default(), "")?.private_key.to_string());
    }
    let mut keys = Vec::new();
    let mut host_keys = Vec::new();
    for text in &options.host_keys {
      let key = decode_secret_key(text, None).map_err(|error| format!("Host key: {error}"))?;
      host_keys.push(HostKey::of(key.public_key()).map_err(|error| error.message)?);
      keys.push(key);
    }
    let mut preferred = Algorithms::new(options.algorithms, &[])?.preferred()?;
    preferred.kex = preferred
      .kex
      .iter()
      .map(|name| match *name {
        kex::EXTENSION_SUPPORT_AS_CLIENT => kex::EXTENSION_SUPPORT_AS_SERVER,
        kex::EXTENSION_OPENSSH_STRICT_KEX_AS_CLIENT => kex::EXTENSION_OPENSSH_STRICT_KEX_AS_SERVER,
        name => name,
      })
      .collect::<Vec<_>>()
      .into();
    let mut config = server::Config::default();
    config.keys = keys;
    config.preferred = preferred;
    config.methods = methods(&options.rules, options.every_rule, 0);
    config.window_size = options.window;
    config.maximum_packet_size = SSH_MAX_PACKET_BYTES;
    config.auth_rejection_time = Duration::ZERO;
    config.inactivity_timeout = None;
    let shared = Arc::new(Shared {
      config: Arc::new(config),
      rules: options.rules,
      every_rule: options.every_rule,
      banner: options.banner,
      fault: options.fault,
      env: options.env,
      subsystems: options.subsystems,
      shell: options.shell,
      channels_max: options.channels_max,
      connect_stderr: options.connect_stderr,
      record: watch::Sender::default(),
      hushed: AtomicBool::new(false),
      confirms: watch::Sender::default(),
      sessions: Mutex::default(),
    });

    let (stop, stopped) = oneshot::channel();
    let (sender, started) = std::sync::mpsc::channel();
    let serving = shared.clone();
    let thread = std::thread::Builder::new()
      .name("ssh-test-server".into())
      .spawn(move || {
        let started = tokio::runtime::Builder::new_current_thread().enable_all().build().and_then(|runtime| {
          let listener = runtime.block_on(TcpListener::bind(("127.0.0.1", 0)))?;
          let address = listener.local_addr()?;
          Ok((runtime, listener, address))
        });
        match started {
          Err(error) => {
            let _ = sender.send(Err(format!("Test server: {error}")));
          }
          Ok((runtime, listener, address)) => {
            let _ = sender.send(Ok((address, runtime.handle().clone())));
            runtime.block_on(async {
              tokio::select! {
                _ = stopped => {}
                () = accept(listener, serving) => {}
              }
            });
          }
        }
      })
      .map_err(|error| format!("Test server: {error}"))?;
    let (address, runtime) = started.recv().map_err(|_| "Test server: its thread ended".to_string())??;
    Ok(TestServer { address, host_keys, shared, runtime, stop: Some(stop), thread: Some(thread) })
  }

  pub fn address(&self) -> SocketAddr {
    self.address
  }

  /// The public halves of `ServerOptions::host_keys`.
  pub fn host_keys(&self) -> &[HostKey] {
    &self.host_keys
  }

  /// What the server saw until now.
  pub fn record(&self) -> ServerRecord {
    self.shared.record.borrow().clone()
  }

  /// Waits until the record is as `wanted` says. It has no time limit.
  pub async fn until(&self, wanted: impl Fn(&ServerRecord) -> bool) -> ServerRecord {
    let mut record = self.shared.record.subscribe();
    // Fails only without a sender, which `self` holds.
    let seen = record.wait_for(|record| wanted(record)).await.map(|record| record.clone());
    seen.unwrap_or_else(|_| self.record())
  }

  /// Confirms the channels that wait (`Fault::SilentAtOpen`).
  pub fn confirm(&self) {
    self.shared.confirms.send_replace(true);
  }

  /// Ends every session with `text` as the reason.
  pub fn disconnect(&self, text: &str) {
    for session in self.sessions() {
      let text = text.to_string();
      self.runtime.spawn(async move { session.disconnect(Disconnect::ByApplication, text, String::new()).await });
    }
  }

  /// Opens a channel at each client. Returns whether one of them took it.
  pub async fn open_channel(&self, kind: ServerChannel) -> Result<bool, String> {
    let sessions = self.sessions();
    let opened = self.runtime.spawn(async move {
      for session in sessions {
        let channel = match kind {
          ServerChannel::Session => session.channel_open_session().await,
          ServerChannel::Agent => session.channel_open_agent().await,
          ServerChannel::X11 => session.channel_open_x11("127.0.0.1", 1).await,
          ServerChannel::DirectTcp => session.channel_open_direct_tcpip("127.0.0.1", 1, "127.0.0.1", 1).await,
          ServerChannel::DirectSocket => session.channel_open_direct_streamlocal("/socket").await,
          ServerChannel::ForwardedTcp => session.channel_open_forwarded_tcpip("127.0.0.1", 1, "127.0.0.1", 1).await,
          ServerChannel::ForwardedSocket => session.channel_open_forwarded_streamlocal("/socket").await,
        };
        match channel {
          Ok(_) => return Ok(true),
          Err(russh::Error::ChannelOpenFailure(_)) => {}
          Err(error) => return Err(format!("Test server: {error}")),
        }
      }
      Ok(false)
    });
    opened.await.map_err(|error| format!("Test server: {error}"))?
  }

  fn sessions(&self) -> Vec<server::Handle> {
    self.shared.sessions().values().cloned().collect()
  }

  /// How many connections it keeps a handle of.
  #[cfg(test)]
  pub(crate) fn handles(&self) -> usize {
    self.shared.sessions().len()
  }
}

impl Drop for TestServer {
  fn drop(&mut self) {
    drop(self.stop.take());
    if let Some(thread) = self.thread.take() {
      let _ = thread.join();
    }
  }
}

/// The methods a client may go on with after `passed` rules.
fn methods(rules: &[LoginRule], every_rule: bool, passed: usize) -> MethodSet {
  let up = if every_rule { passed..(passed + 1).min(rules.len()) } else { 0..rules.len() };
  let mut methods: Vec<MethodKind> = Vec::new();
  for rule in &rules[up] {
    if !methods.contains(&rule.method()) {
      methods.push(rule.method());
    }
  }
  MethodSet::from(methods.as_slice())
}

async fn accept(listener: TcpListener, shared: Arc<Shared>) {
  loop {
    // An accept can fail for one connection (it was closed again).
    let Ok((socket, _)) = listener.accept().await else {
      tokio::task::yield_now().await;
      continue;
    };
    // An answer to a ping would hold back the window adjust behind it for a
    // delayed ACK. A socket that refuses it is dead, which the login sees.
    let _ = socket.set_nodelay(true);
    let mut number = 0;
    shared.record.send_modify(|record| {
      record.connections += 1;
      record.open += 1;
      number = record.connections;
    });
    let stream = Watched { socket, shared: shared.clone(), said: false };
    let client = Client { shared: shared.clone(), passed: 0, round: 0, channels: HashMap::new() };
    let shared = shared.clone();
    tokio::spawn(async move {
      if let Ok(session) = server::run_stream(shared.config.clone(), stream, client).await {
        shared.sessions().insert(number, session.handle());
        let _ = session.await;
        shared.sessions().remove(&number);
      }
      shared.record.send_modify(|record| record.open -= 1);
    });
  }
}

/// A connection that counts its bytes, and can go silent.
struct Watched<S> {
  socket: S,
  shared: Arc<Shared>,
  /// Whether the version line went out.
  said: bool,
}

impl<S: AsyncRead + Unpin> AsyncRead for Watched<S> {
  fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
    let before = buf.filled().len();
    let read = Pin::new(&mut self.socket).poll_read(cx, buf);
    let new = buf.filled().len() - before;
    if new > 0 {
      self.shared.record.send_modify(|record| record.received += new);
    }
    read
  }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Watched<S> {
  fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, data: &[u8]) -> Poll<io::Result<usize>> {
    let hushed = self.said && self.shared.fault == Some(Fault::SilentAfterVersion);
    if hushed || self.shared.hushed.load(Ordering::SeqCst) {
      return Poll::Ready(Ok(data.len()));
    }
    let written = Pin::new(&mut self.socket).poll_write(cx, data);
    // russh writes the line, a few bytes, at once.
    self.said |= written.is_ready();
    if let Poll::Ready(Ok(count)) = written {
      self.shared.record.send_modify(|record| record.sent += count);
    }
    written
  }

  fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
    Pin::new(&mut self.socket).poll_flush(cx)
  }

  fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
    Pin::new(&mut self.socket).poll_shutdown(cx)
  }
}

/// One client: its login and its channels.
struct Client {
  shared: Arc<Shared>,
  /// Rules it met.
  passed: usize,
  /// Rounds of questions it answered.
  round: usize,
  channels: HashMap<ChannelId, Slot>,
}

impl Slot {
  /// Whether its program ended, and the server closed the channel with it.
  /// russh says nothing then when the client closes it too.
  fn is_over(&self) -> bool {
    self.channel.is_none() && self.told.receiver_count() == 0
  }
}

/// A channel, and what the client told it.
struct Slot {
  /// Taken by the program.
  channel: Option<Channel<Msg>>,
  told: watch::Sender<Told>,
  /// Whether the record counts it as closed. A kill and the close of the
  /// client can cross.
  counted: Arc<AtomicBool>,
}

impl Client {
  /// Judges a login: `meets` says whether it is what a rule asks.
  fn judge(&mut self, login: String, meets: impl Fn(&LoginRule) -> bool) -> Result<server::Auth, russh::Error> {
    self.shared.record.send_modify(|record| record.logins.push(login));
    self.judge_unseen(meets)
  }

  fn judge_unseen(&mut self, meets: impl Fn(&LoginRule) -> bool) -> Result<server::Auth, russh::Error> {
    let refuse = |methods| server::Auth::Reject { proceed_with_methods: Some(methods), partial_success: false };
    match self.shared.fault {
      Some(Fault::SilentAtLogin) => self.shared.hushed.store(true, Ordering::SeqCst),
      Some(Fault::HangUpAtLogin) => return Err(russh::Error::Disconnect),
      Some(Fault::NoOtherLogin) => return Ok(refuse(MethodSet::empty())),
      _ => {}
    }
    let rules = &self.shared.rules;
    if !self.shared.every_rule {
      let met = rules.iter().any(meets);
      return Ok(if met { server::Auth::Accept } else { refuse(methods(rules, false, 0)) });
    }
    if !rules.get(self.passed).is_some_and(meets) {
      return Ok(refuse(methods(rules, true, self.passed)));
    }
    self.passed += 1;
    if self.passed == rules.len() {
      return Ok(server::Auth::Accept);
    }
    let left = methods(rules, true, self.passed);
    Ok(server::Auth::Reject { proceed_with_methods: Some(left), partial_success: true })
  }

  fn tell(&self, id: ChannelId, tell: impl FnOnce(&mut Told)) {
    if let Some(slot) = self.channels.get(&id) {
      slot.told.send_modify(tell);
    }
  }

  /// Runs `script` in a channel, and tells the client so.
  fn start(&mut self, id: ChannelId, script: &str, session: &mut server::Session) -> Result<(), russh::Error> {
    let Some(slot) = self.channels.get_mut(&id) else { return Ok(()) };
    let Some(channel) = slot.channel.take() else { return session.channel_failure(id) };
    session.channel_success(id)?;
    let (read, write) = channel.split();
    slot.told.send_modify(|told| told.dies_after = dies_after(script));
    let program = Program { id, handle: session.handle(), read, write, told: slot.told.subscribe() };
    let script = script.to_string();
    let (shared, counted) = (self.shared.clone(), slot.counted.clone());
    tokio::spawn(async move {
      if program.run(&script).await {
        shared.closed(&counted);
      }
    });
    Ok(())
  }

  /// The questions of the interactive rule that is up.
  fn rounds(&self) -> Option<&Vec<Round>> {
    let first = if self.shared.every_rule { self.passed } else { 0 };
    let mut rules = self.shared.rules.iter().skip(first);
    let up =
      if self.shared.every_rule { rules.next() } else { rules.find(|rule| matches!(rule, LoginRule::Interactive(_))) };
    match up {
      Some(LoginRule::Interactive(rounds)) => Some(rounds),
      _ => None,
    }
  }
}

impl server::Handler for Client {
  type Error = russh::Error;

  async fn authentication_banner(&mut self) -> Result<Option<String>, russh::Error> {
    Ok(self.shared.banner.clone())
  }

  async fn auth_none(&mut self, _user: &str) -> Result<server::Auth, russh::Error> {
    self.judge("none".into(), |rule| *rule == LoginRule::None)
  }

  async fn auth_password(&mut self, _user: &str, password: &str) -> Result<server::Auth, russh::Error> {
    self.judge("password".into(), |rule| matches!(rule, LoginRule::Password(wanted) if wanted == password))
  }

  async fn auth_publickey_offered(
    &mut self,
    _user: &str,
    _offer: PublicKeyOffer<'_>,
  ) -> Result<server::Auth, russh::Error> {
    self.shared.record.send_modify(|record| record.logins.push("publickey offer".into()));
    Ok(server::Auth::Accept)
  }

  async fn auth_publickey(&mut self, _user: &str, key: VerifiedPublicKey<'_>) -> Result<server::Auth, russh::Error> {
    let fingerprint = HostKey::of(key.public_key).map_err(|_| russh::Error::Inconsistent)?.fingerprint;
    let signature = match key.algorithm {
      Algorithm::Rsa { hash: None } => "ssh-rsa",
      algorithm => algorithm.as_str(),
    };
    self
      .judge(format!("publickey {signature}"), |rule| matches!(rule, LoginRule::Key(wanted) if *wanted == fingerprint))
  }

  async fn auth_keyboard_interactive<'a>(
    &'a mut self,
    _user: &str,
    _submethods: &str,
    response: Option<Response<'a>>,
  ) -> Result<server::Auth, russh::Error> {
    let Some(rounds) = self.rounds().cloned() else {
      return self.judge("keyboard-interactive".into(), |_| false);
    };
    match response {
      None => {
        self.shared.record.send_modify(|record| record.logins.push("keyboard-interactive".into()));
        self.round = 0;
      }
      Some(answers) => {
        let answers: Vec<_> = answers.collect();
        let wanted = rounds.get(self.round).map(|round| round.answers.as_slice()).unwrap_or_default();
        if answers.len() != wanted.len()
          || answers.iter().zip(wanted).any(|(given, wanted)| given[..] != *wanted.as_bytes())
        {
          return self.judge_unseen(|_| false);
        }
        self.round += 1;
      }
    }
    match rounds.get(self.round) {
      None => self.judge_unseen(|rule| matches!(rule, LoginRule::Interactive(_))),
      Some(round) => Ok(server::Auth::Partial {
        name: round.name.clone().into(),
        instructions: round.instructions.clone().into(),
        prompts: round.prompts.iter().map(|(text, echo)| (Cow::Owned(text.clone()), *echo)).collect::<Vec<_>>().into(),
      }),
    }
  }

  async fn auth_succeeded(&mut self, _session: &mut server::Session) -> Result<(), russh::Error> {
    self.shared.record.send_modify(|record| record.sessions += 1);
    Ok(())
  }

  async fn channel_open_session(
    &mut self,
    channel: Channel<Msg>,
    reply: server::ChannelOpenHandle,
    session: &mut server::Session,
  ) -> Result<(), russh::Error> {
    self.shared.record.send_modify(|record| record.channels += 1);
    self.channels.retain(|_, slot| !slot.is_over());
    if self.channels.len() >= self.shared.channels_max {
      reply.reject(ChannelOpenFailure::ResourceShortage).await;
      return Ok(());
    }
    let id = channel.id();
    self.channels.insert(id, Slot { channel: Some(channel), told: watch::Sender::default(), counted: Arc::default() });
    match self.shared.fault {
      Some(Fault::SilentAtOpen) => {
        let shared = self.shared.clone();
        tokio::spawn(async move {
          // Fails only without a sender, which `shared` holds.
          let _ = shared.confirms.subscribe().wait_for(|confirms| *confirms).await;
          reply.accept().await;
        });
      }
      Some(Fault::EndsTwiceAtOpen) => {
        let handle = session.handle();
        // The handle's messages wait for russh's loop, which runs this.
        tokio::spawn(async move {
          reply.accept().await;
          for _ in 0..2 {
            let _ = handle.exit_signal_request(id, Sig::KILL, false, String::new(), String::new()).await;
          }
        });
      }
      _ => reply.accept().await,
    }
    Ok(())
  }

  /// Connects, as an OpenSSH server does without `PermitOpen`.
  async fn channel_open_direct_tcpip(
    &mut self,
    channel: Channel<Msg>,
    host: &str,
    port: u32,
    _from: &str,
    _from_port: u32,
    reply: server::ChannelOpenHandle,
    _session: &mut server::Session,
  ) -> Result<(), russh::Error> {
    self.shared.record.send_modify(|record| record.channels += 1);
    let address = format!("{host}:{port}");
    let stderr = pattern(self.shared.connect_stderr);
    tokio::spawn(async move {
      let Ok(mut socket) = TcpStream::connect(address).await else {
        return reply.reject(ChannelOpenFailure::ConnectFailed).await;
      };
      reply.accept().await;
      if channel.extended_data_bytes(STDERR, stderr).await.is_err() {
        return;
      }
      // An error is the end of one of the two, which the other one sees.
      let _ = tokio::io::copy_bidirectional(&mut channel.into_stream(), &mut socket).await;
    });
    Ok(())
  }

  async fn env_request(
    &mut self,
    id: ChannelId,
    name: &str,
    value: &str,
    session: &mut server::Session,
  ) -> Result<(), russh::Error> {
    if self.shared.fault == Some(Fault::SilentAtEnv) {
      return Ok(());
    }
    if !self.shared.env.iter().any(|known| known == name) {
      return session.channel_failure(id);
    }
    self.tell(id, |told| {
      told.env.insert(name.into(), value.into());
    });
    session.channel_success(id)
  }

  async fn pty_request(
    &mut self,
    id: ChannelId,
    term: &str,
    cols: u32,
    rows: u32,
    _pix_width: u32,
    _pix_height: u32,
    _modes: &[(Pty, u32)],
    session: &mut server::Session,
  ) -> Result<(), russh::Error> {
    self.tell(id, |told| {
      told.term = term.into();
      told.size = Some((cols, rows));
    });
    session.channel_success(id)
  }

  async fn window_change_request(
    &mut self,
    id: ChannelId,
    cols: u32,
    rows: u32,
    _pix_width: u32,
    _pix_height: u32,
    _session: &mut server::Session,
  ) -> Result<(), russh::Error> {
    self.tell(id, |told| told.size = Some((cols, rows)));
    Ok(())
  }

  async fn signal(&mut self, id: ChannelId, signal: Sig, _session: &mut server::Session) -> Result<(), russh::Error> {
    // One that comes for a program that is dead goes to nobody.
    if self.channels.get(&id).is_some_and(|slot| slot.told.borrow().is_killed()) {
      return Ok(());
    }
    self.shared.record.send_modify(|record| record.signals.push(signal_name(&signal)));
    self.tell(id, |told| {
      told.kills += usize::from(matches!(signal, Sig::KILL));
      told.signal = Some(signal);
    });
    Ok(())
  }

  async fn exec_request(
    &mut self,
    id: ChannelId,
    line: &[u8],
    session: &mut server::Session,
  ) -> Result<(), russh::Error> {
    let line = String::from_utf8_lossy(line).into_owned();
    match self.shared.fault {
      Some(Fault::SilentAtCommand) => return Ok(()),
      Some(Fault::ClosesAtCommand) => {
        self.channels.remove(&id);
        return session.close(id);
      }
      _ => {}
    }
    self.shared.record.send_modify(|record| record.commands.push(line.clone()));
    self.start(id, &line, session)
  }

  async fn shell_request(&mut self, id: ChannelId, session: &mut server::Session) -> Result<(), russh::Error> {
    let script = self.shared.shell.clone();
    self.start(id, &script, session)
  }

  async fn subsystem_request(
    &mut self,
    id: ChannelId,
    name: &str,
    session: &mut server::Session,
  ) -> Result<(), russh::Error> {
    let script = self.shared.subsystems.iter().find(|(known, _)| known == name).map(|(_, script)| script.clone());
    match script {
      Some(script) => self.start(id, &script, session),
      None => session.channel_failure(id),
    }
  }

  async fn channel_close(&mut self, id: ChannelId, _session: &mut server::Session) -> Result<(), russh::Error> {
    // A connection has no slot, and no kill.
    let counted = self.channels.remove(&id).map(|slot| slot.counted).unwrap_or_default();
    self.shared.closed(&counted);
    Ok(())
  }
}
