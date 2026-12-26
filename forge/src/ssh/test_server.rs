//! An SSH server in this process, for tests: russh's own server on a thread
//! and a runtime of its own, so a test thread that blocks does not stop it.
//!
//! It listens on loopback, takes the logins its options describe, and keeps
//! a record of what it saw. Its public interface holds no russh type, as
//! `forge::ssh` itself.

use std::borrow::Cow;
use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll};
use std::thread::JoinHandle;
use std::time::Duration;

use russh::keys::{decode_secret_key, Algorithm};
use russh::server::{self, Msg, PublicKeyOffer, Response, VerifiedPublicKey};
use russh::{kex, Channel, Disconnect, MethodKind, MethodSet};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpListener;
use tokio::sync::{oneshot, watch};

use super::algorithms::{AlgorithmChoice, Algorithms};
use super::keys::HostKey;
use super::{SSH_MAX_PACKET_BYTES, SSH_WINDOW_BYTES};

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
  pub fault: Option<Fault>,
}

impl Default for ServerOptions {
  fn default() -> ServerOptions {
    ServerOptions {
      host_keys: Vec::new(),
      rules: Vec::new(),
      every_rule: false,
      algorithms: AlgorithmChoice::default(),
      window: SSH_WINDOW_BYTES,
      banner: None,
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
  /// Bytes that arrived, of all connections.
  pub received: usize,
  /// The method of each login request, in order: "password", "publickey
  /// rsa-sha2-512".
  pub logins: Vec<String>,
  /// Logins that passed.
  pub sessions: usize,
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
  hushed: AtomicBool,
  sessions: Mutex<Vec<server::Handle>>,
}

impl TestServer {
  /// Starts a server on a free loopback port.
  pub fn start(options: ServerOptions) -> Result<TestServer, String> {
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
      record: watch::Sender::default(),
      hushed: AtomicBool::new(false),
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
    self.shared.sessions.lock().unwrap_or_else(PoisonError::into_inner).clone()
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
    shared.record.send_modify(|record| {
      record.connections += 1;
      record.open += 1;
    });
    let stream = Watched { socket, shared: shared.clone(), said: false };
    let client = Client { shared: shared.clone(), passed: 0, round: 0 };
    let shared = shared.clone();
    tokio::spawn(async move {
      if let Ok(session) = server::run_stream(shared.config.clone(), stream, client).await {
        shared.sessions.lock().unwrap_or_else(PoisonError::into_inner).push(session.handle());
        let _ = session.await;
      }
      shared.record.send_modify(|record| record.open -= 1);
    });
  }
}

/// A connection that counts what arrives, and can go silent.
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
    written
  }

  fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
    Pin::new(&mut self.socket).poll_flush(cx)
  }

  fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
    Pin::new(&mut self.socket).poll_shutdown(cx)
  }
}

/// One client's login.
struct Client {
  shared: Arc<Shared>,
  /// Rules it met.
  passed: usize,
  /// Rounds of questions it answered.
  round: usize,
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
      Some(Fault::SilentAfterVersion) | None => {}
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

  /// A channel that takes everything and answers nothing.
  async fn channel_open_session(
    &mut self,
    mut channel: Channel<Msg>,
    reply: server::ChannelOpenHandle,
    _session: &mut server::Session,
  ) -> Result<(), russh::Error> {
    reply.accept().await;
    tokio::spawn(async move { while channel.wait().await.is_some() {} });
    Ok(())
  }
}
