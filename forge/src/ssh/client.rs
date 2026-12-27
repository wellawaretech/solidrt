//! Connecting, logging in, and ending a session.
//!
//! Everything here runs on the forge I/O runtime, so a session goes on while
//! the host's thread is busy. The host drives a login through `Connecting`:
//! it gets a `Step` for each question only the app can answer, and the
//! session at the end.

use std::future::Future;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use russh::client::{self, AuthResult, DisconnectReason, KeyboardInteractiveAuthResponse, RekeyServerKey};
use russh::keys::agent::AgentIdentity;
use russh::keys::signature::Signer as _;
use russh::keys::ssh_encoding::Encode;
use russh::keys::ssh_key::private::KeypairData;
use russh::keys::ssh_key::{self, Signature};
use russh::keys::{Algorithm, HashAlg, PrivateKey, PublicKeyOrCertificate};
use russh::{Channel, ChannelId, ChannelOpenFailure, Disconnect, MethodSet, Names, Sig, SshId};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::Instant;
use zeroize::Zeroizing;

use super::algorithms::{AlgorithmChoice, Algorithms, NegotiatedAlgorithms};
use super::channel::{
  self, ChannelIo, ChannelStream, Channels, Child, Command, CommandOptions, Plan, ShellOptions, Start, UnreadLimits,
};
use super::error::{clip, KeyProblem, SshError, SshErrorCode};
use super::hello::{host_key_bits, listen};
use super::keys::{read_private_key, HostKey, HostKeyPin};
use super::transport::{Duplex, End, Switch};
use super::{
  SSH_BANNER_MAX_BYTES, SSH_CHANNEL_SLOTS, SSH_CLIENT_ID, SSH_CLOSE_GRACE_MS, SSH_CONNECT_TIMEOUT_MS,
  SSH_KEEPALIVE_MISSED, SSH_KEEPALIVE_MS, SSH_KILLED_LINGER_MS, SSH_MAX_PACKET_BYTES, SSH_OPEN_TIMEOUT_MS,
  SSH_RSA_MAX_BITS, SSH_STDERR_WAIT_MS, SSH_WAIT_FOR_KILLED_MS, SSH_WINDOW_BYTES,
};
use crate::io_runtime;
use crate::net;
#[cfg(feature = "p2p")]
use crate::p2p;
use crate::value::Value;
use crate::wire::BoundedWrite;

/// Channels the server may open: none. russh then refuses each one before it
/// keeps anything for it, and `Client` refuses what would still come.
const SERVER_CHANNELS_MAX: usize = 0;

// ---- Options -----------------------------------------------------------------

/// One way to log in. It holds secrets, so it has no `Debug`.
pub enum Auth {
  /// No proof at all, for a server that asks for none.
  None,
  /// forge wipes its copy after the login. russh makes one of its own, and
  /// does not wipe that.
  Password(Zeroizing<String>),
  /// A private key as text, in a format `parse_private_key` reads.
  Key { text: Zeroizing<String>, passphrase: Option<Zeroizing<String>> },
  /// The server asks and the app answers: `Step::Challenge`.
  KeyboardInteractive,
}

/// The `Auth` that logged in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthMethod {
  None,
  Password,
  PublicKey,
  KeyboardInteractive,
}

impl Auth {
  pub fn password(password: String) -> Auth {
    Auth::Password(Zeroizing::new(password))
  }

  /// `text` is a private key, in a format `parse_private_key` reads.
  pub fn key(text: String, passphrase: Option<String>) -> Auth {
    Auth::Key { text: Zeroizing::new(text), passphrase: passphrase.map(Zeroizing::new) }
  }
}

impl AuthMethod {
  pub fn as_str(self) -> &'static str {
    match self {
      AuthMethod::None => "none",
      AuthMethod::Password => "password",
      AuthMethod::PublicKey => "publickey",
      AuthMethod::KeyboardInteractive => "keyboard-interactive",
    }
  }
}

/// Who decides that a server is the right one.
#[derive(Clone, Debug)]
pub enum HostKeyCheck {
  /// One of these keys.
  Pins(Vec<HostKeyPin>),
  /// The app: `Step::HostKey`.
  Ask,
}

/// How a dead link is found: a session without an answer to `max_missed`
/// probes in a row, one each `interval`, ends, and so does a write without
/// progress for as long.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeepAlive {
  interval: Duration,
  max_missed: u32,
}

impl KeepAlive {
  pub fn new(interval: Duration, max_missed: u32) -> Result<KeepAlive, String> {
    if interval.is_zero() {
      return Err("keepAlive.intervalMs must be more than 0".into());
    }
    if max_missed == 0 {
      return Err("keepAlive.maxMissed must be 1 or more (keepAlive: false turns it off)".into());
    }
    Ok(KeepAlive { interval, max_missed })
  }

  /// The longest a dead link goes unseen.
  pub fn bound(&self) -> Duration {
    self.interval.saturating_mul(self.max_missed.saturating_add(1))
  }
}

impl Default for KeepAlive {
  fn default() -> KeepAlive {
    KeepAlive { interval: Duration::from_millis(SSH_KEEPALIVE_MS), max_missed: SSH_KEEPALIVE_MISSED }
  }
}

/// How to connect: checked when it is made, so a wrong value never opens a
/// connection.
pub struct ConnectOptions {
  username: String,
  auth: Vec<Auth>,
  host_key: HostKeyCheck,
  algorithms: Algorithms,
  /// For the name lookup, TCP, the handshake and the login, without the time
  /// a `Step` waits for its answer. It starts after the keys of `auth` are
  /// read: an encrypted one has bounds of its own, and waits its turn.
  pub timeout: Duration,
  /// `None`: nothing bounds a dead link.
  pub keep_alive: Option<KeepAlive>,
  /// The most time that a new program waits until the ones killed before it
  /// are gone, from the last kill on. Zero: it does not wait, and the server
  /// can refuse it. A server that answers has no killed program for much
  /// longer than `SSH_KILLED_LINGER_MS`, so more than that seldom matters.
  pub wait_for_killed: Duration,
  /// How long the server may take to open a channel, and to close one.
  pub(crate) open_timeout: Duration,
  /// `SSH_STDERR_WAIT_MS`, which a test changes.
  pub(crate) stderr_wait: Duration,
  /// `SSH_KILLED_LINGER_MS`, which a test changes.
  pub(crate) killed_linger: Duration,
}

impl ConnectOptions {
  /// `auth` is tried in order. Fails on an empty `auth`, an empty list of
  /// pins, and a list of algorithms that `Algorithms::new` refuses.
  pub fn new(
    username: &str,
    auth: Vec<Auth>,
    host_key: HostKeyCheck,
    algorithms: AlgorithmChoice,
  ) -> Result<ConnectOptions, String> {
    if auth.is_empty() {
      return Err("auth is empty (\"none\" logs in without a proof)".into());
    }
    let pins: &[HostKeyPin] = match &host_key {
      HostKeyCheck::Pins(pins) if pins.is_empty() => return Err("hostKey has no key".into()),
      HostKeyCheck::Pins(pins) => pins,
      HostKeyCheck::Ask => &[],
    };
    Ok(ConnectOptions {
      username: username.to_string(),
      algorithms: Algorithms::new(algorithms, pins)?,
      auth,
      host_key,
      timeout: Duration::from_millis(SSH_CONNECT_TIMEOUT_MS),
      keep_alive: Some(KeepAlive::default()),
      wait_for_killed: Duration::from_millis(SSH_WAIT_FOR_KILLED_MS),
      open_timeout: Duration::from_millis(SSH_OPEN_TIMEOUT_MS),
      stderr_wait: Duration::from_millis(SSH_STDERR_WAIT_MS),
      killed_linger: Duration::from_millis(SSH_KILLED_LINGER_MS),
    })
  }
}

// ---- The steps of a login ----------------------------------------------------

/// What a keyboard-interactive server asks (RFC 4256).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Challenge {
  /// The entry of `ConnectOptions::auth` that this belongs to.
  pub entry: usize,
  pub name: String,
  pub instructions: String,
  /// Empty for a text the user should only see: its answer is not used.
  pub prompts: Vec<Prompt>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prompt {
  pub text: String,
  /// Whether the user may see what they type.
  pub echo: bool,
}

/// `{ name, instructions, prompts: [{ text, echo }] }`.
impl From<Challenge> for Value {
  fn from(challenge: Challenge) -> Value {
    let prompts = challenge
      .prompts
      .into_iter()
      .map(|prompt| Value::map([("text", Value::from(prompt.text)), ("echo", Value::from(prompt.echo))]));
    Value::map([
      ("name", Value::from(challenge.name)),
      ("instructions", Value::from(challenge.instructions)),
      ("prompts", Value::list(prompts)),
    ])
  }
}

impl Challenge {
  /// Whether `answers` fit: one for each prompt.
  pub fn check(&self, answers: &[String]) -> Result<(), String> {
    if self.prompts.is_empty() || answers.len() == self.prompts.len() {
      return Ok(());
    }
    Err(format!("keyboardInteractive must give {} answers, not {}", self.prompts.len(), answers.len()))
  }
}

/// Answers one `Step`. Dropped without an answer it refuses.
pub struct Answer<T>(oneshot::Sender<T>);

impl<T> Answer<T> {
  pub fn give(self, value: T) {
    // The login ended in the meantime: nobody wants the answer.
    let _ = self.0.send(value);
  }

  /// Resolves once nothing waits for the answer.
  #[cfg(test)]
  pub(crate) async fn unwanted(&mut self) {
    self.0.closed().await;
  }
}

pub enum Step {
  /// Whether this key is the server's. No login data went out yet.
  HostKey(HostKey, Answer<bool>),
  Challenge(Challenge, Answer<Vec<String>>),
  /// The last step.
  Done(Result<Session, SshError>),
}

/// A login under way. Dropping it ends the login and closes the socket, in
/// every phase, and returns at once: the read of a key that is under way
/// goes on to its own end.
pub struct Connecting {
  switch: Switch,
  steps: mpsc::UnboundedReceiver<Step>,
  done: bool,
}

impl Connecting {
  /// The next step. After `Step::Done` there is none: it answers with an
  /// error, at once.
  pub async fn next(&mut self) -> Step {
    // The session holds a sender, so the channel stays open.
    let step = if self.done { None } else { self.steps.recv().await };
    self.done |= matches!(step, None | Some(Step::Done(_)));
    step.unwrap_or_else(|| Step::Done(Err(SshError::new(SshErrorCode::Protocol, "There is no SSH login to wait for"))))
  }
}

impl Drop for Connecting {
  fn drop(&mut self) {
    if !self.done {
      self.switch.trip(End::Closed);
    }
  }
}

/// The way to the app's own functions.
#[derive(Clone)]
struct Asks {
  steps: mpsc::UnboundedSender<Step>,
  /// Whether a step waits for its answer.
  asking: watch::Sender<bool>,
  switch: Switch,
}

impl Asks {
  /// The app's answer to `step`, `None` when it gave none. Fails when the
  /// login ends first: a user must not think about a server that is gone.
  async fn ask<T>(&self, step: impl FnOnce(Answer<T>) -> Step) -> Result<Option<T>, End> {
    struct Asking<'a>(&'a watch::Sender<bool>);
    impl Drop for Asking<'_> {
      fn drop(&mut self) {
        self.0.send_replace(false);
      }
    }
    let (answer, given) = oneshot::channel();
    self.asking.send_replace(true);
    let _asking = Asking(&self.asking);
    if self.steps.send(step(Answer(answer))).is_err() {
      return Ok(None);
    }
    tokio::select! {
      biased;
      end = self.switch.ended() => Err(end),
      given = given => Ok(given.ok()),
      // russh does not read while it waits for the app.
      () = self.switch.peer_left() => Err(End::Gone),
    }
  }
}

/// Resolves when `timeout` passed, not counting the time that `asking` was
/// true.
pub(crate) async fn deadline(timeout: Duration, asking: watch::Sender<bool>) {
  let mut state = asking.subscribe();
  let mut left = timeout;
  loop {
    let started = Instant::now();
    // `wait_for` fails only without a sender, and `asking` is one.
    tokio::select! {
      biased;
      _ = state.wait_for(|asking| *asking) => {}
      () = tokio::time::sleep(left) => return,
    }
    left = left.saturating_sub(started.elapsed());
    let _ = state.wait_for(|asking| !*asking).await;
  }
}

// ---- Connecting ----------------------------------------------------------------

/// Connects to `host` (a name or an address) and logs in.
pub fn connect(host: &str, port: u16, options: ConnectOptions) -> Connecting {
  let peer = peer_name(host, port);
  let (host, name) = (host.to_string(), peer.clone());
  start(peer, options, async move {
    let unreachable =
      |error: std::io::Error| SshError::new(SshErrorCode::Unreachable, format!("Connect to {name}: {error}"));
    let stream = TcpStream::connect((host.as_str(), port)).await.map_err(unreachable)?;
    // Without it a key press can wait for the answer to the one before. A
    // socket that refuses it is dead, which the handshake reports.
    let _ = stream.set_nodelay(true);
    let address = stream.peer_addr().ok();
    Ok(Opened { stream: Box::new(BoundedWrite::new(stream)), address })
  })
}

/// A stream that is there already, for a session to run over.
pub enum Carrier {
  /// Of `net::Conn::take`.
  Net(net::Carrier),
  /// Of `p2p::Stream::take_io`. The connection's own tasks stay on the
  /// runtime of its endpoint, so the session waits while that one is busy.
  #[cfg(feature = "p2p")]
  P2p(p2p::ConnIo),
  /// Of `ChannelStream::take`: a jump through another session, which stays
  /// open for this one.
  Ssh(ChannelIo),
}

impl Carrier {
  /// The peer in a message.
  fn peer(&self) -> String {
    match self {
      Carrier::Net(carrier) => match carrier.peer_addr() {
        Ok(address) => address.to_string(),
        Err(_) => "a closed connection".into(),
      },
      #[cfg(feature = "p2p")]
      Carrier::P2p(io) => format!("the p2p peer {}", io.remote_id()),
      Carrier::Ssh(io) => io.peer().to_string(),
    }
  }

  /// Only on the I/O runtime, which gets the socket.
  fn open(self) -> std::io::Result<Opened> {
    let stream: Box<dyn Duplex> = match self {
      Carrier::Net(mut carrier) => {
        carrier.rehome()?;
        match carrier {
          net::Carrier::Tcp(stream) => Box::new(BoundedWrite::new(stream)),
          #[cfg(feature = "tls")]
          net::Carrier::Tls(stream) => stream,
        }
      }
      #[cfg(feature = "p2p")]
      Carrier::P2p(io) => Box::new(io),
      Carrier::Ssh(io) => Box::new(io),
    };
    Ok(Opened { stream, address: None })
  }
}

/// Logs in over `carrier`, which ends with the session, and with a login
/// that fails.
pub fn connect_over(carrier: Carrier, options: ConnectOptions) -> Connecting {
  let peer = carrier.peer();
  let name = peer.clone();
  start(peer, options, async move {
    carrier.open().map_err(|error| SshError::new(SshErrorCode::Unreachable, format!("Connect over {name}: {error}")))
  })
}

/// The server in a message. Only an IPv6 address has a colon.
pub(crate) fn peer_name(host: &str, port: u16) -> String {
  if host.contains(':') {
    format!("[{host}]:{port}")
  } else {
    format!("{host}:{port}")
  }
}

/// What a session runs over.
pub(crate) struct Opened {
  pub(crate) stream: Box<dyn Duplex>,
  pub(crate) address: Option<SocketAddr>,
}

/// Logs in over what `open` gives. `peer`: the server's name in messages.
pub(crate) fn start(
  peer: String,
  options: ConnectOptions,
  open: impl Future<Output = Result<Opened, SshError>> + Send + 'static,
) -> Connecting {
  let (sender, steps) = mpsc::unbounded_channel();
  let switch = Switch::new();
  let login = Login {
    switch: switch.clone(),
    asks: Asks { steps: sender.clone(), asking: watch::Sender::new(false), switch: switch.clone() },
    shared: Arc::new(Shared {
      peer,
      pinned_types: options.algorithms.pinned_types().map(<[String]>::to_vec),
      facts: Mutex::default(),
      channels: Channels::default(),
    }),
  };
  io_runtime::handle().spawn(async move {
    let result = login.run(options, open).await;
    // A `Connecting` that is gone drops the session, which closes it.
    let _ = sender.send(Step::Done(result));
  });
  Connecting { switch, steps, done: false }
}

/// What the handshake and the login find out, for messages and the session.
#[derive(Default)]
struct Facts {
  phase: Phase,
  /// What the server said in the clear, during the handshake.
  hello: Option<Vec<u8>>,
  host_key: Option<HostKey>,
  algorithms: Option<NegotiatedAlgorithms>,
  banner: String,
}

#[derive(Clone, Copy, Default)]
enum Phase {
  #[default]
  Handshake,
  Login,
  Session,
}

pub(crate) struct Shared {
  peer: String,
  pinned_types: Option<Vec<String>>,
  facts: Mutex<Facts>,
  channels: Channels,
}

impl Shared {
  fn facts(&self) -> MutexGuard<'_, Facts> {
    self.facts.lock().unwrap_or_else(PoisonError::into_inner)
  }

  /// Where a message begins: "SSH login to example.com:22".
  fn phase(&self) -> String {
    let phase = match self.facts().phase {
      Phase::Handshake => "SSH handshake with",
      Phase::Login => "SSH login to",
      Phase::Session => "SSH session with",
    };
    format!("{phase} {}", self.peer)
  }

  fn explain(&self, failure: Failure) -> SshError {
    let error = match failure {
      Failure::Ssh(error) => return error,
      Failure::Russh(error) => error,
    };
    let phase = self.phase();
    if matches!(error, russh::Error::WrongServerSig) {
      let bits = self.facts().hello.as_deref().and_then(host_key_bits);
      if let Some(bits) = bits.filter(|bits| *bits > SSH_RSA_MAX_BITS) {
        let text = format!(
          "{phase}: the server's RSA host key has {bits} bits, and one over {SSH_RSA_MAX_BITS} bits cannot be checked"
        );
        return SshError::host_key(text, None);
      }
    }
    SshError::from_russh(&phase, self.pinned_types.as_deref(), &error)
  }
}

/// An `Auth` with its key read.
enum Proof {
  None,
  Password(Zeroizing<String>),
  Key(Arc<PrivateKey>),
  KeyboardInteractive,
}

/// What the server says to one proof.
enum Verdict {
  Accepted,
  Refused {
    methods: MethodSet,
    partial: bool,
  },
  /// Not sent: the server takes no signature that this side makes.
  Skipped,
}

impl From<AuthResult> for Verdict {
  fn from(result: AuthResult) -> Verdict {
    match result {
      AuthResult::Success => Verdict::Accepted,
      AuthResult::Failure { remaining_methods, partial_success } => {
        Verdict::Refused { methods: remaining_methods, partial: partial_success }
      }
    }
  }
}

struct Login {
  switch: Switch,
  asks: Asks,
  shared: Arc<Shared>,
}

impl Login {
  async fn run(
    self,
    mut options: ConnectOptions,
    open: impl Future<Output = Result<Opened, SshError>>,
  ) -> Result<Session, SshError> {
    let auth = std::mem::take(&mut options.auth);
    let timeout = options.timeout;
    let ended = async {
      match self.switch.ended().await {
        // The login itself then fails, and says more.
        End::Gone => std::future::pending().await,
        end => end,
      }
    };
    let result = tokio::select! {
      biased;
      end = ended => Err(end.into_error(&self.shared.phase())),
      result = async {
        // First, so a bad key costs no connection and no time of the
        // deadline.
        let proofs = read_proofs(auth).await?;
        tokio::select! {
          biased;
          result = self.log_in(options, proofs, open) => result,
          () = deadline(timeout, self.asks.asking.clone()) => {
            self.switch.trip(End::Timeout);
            Err(End::Timeout.into_error(&self.shared.phase()))
          }
        }
      } => result,
    };
    if result.is_err() {
      // russh's loop ends by itself once the handle is gone, so this decides
      // only when it cannot see that: in a write that the server does not
      // take, such as the answer to a key exchange that came right behind a
      // refusal.
      self.switch.trip(End::Closed);
    }
    result
  }

  async fn log_in(
    &self,
    options: ConnectOptions,
    proofs: Vec<Proof>,
    open: impl Future<Output = Result<Opened, SshError>>,
  ) -> Result<Session, SshError> {
    let config = config(&options)?;
    let opened = open.await?;
    self.shared.facts().hello = Some(Vec::new());
    let shared = self.shared.clone();
    let stream = listen(opened.stream, move |bytes| match &mut shared.facts().hello {
      Some(hello) => {
        hello.extend_from_slice(bytes);
        true
      }
      None => false,
    });
    let transport = self.switch.connect(Box::new(stream), options.keep_alive.map(|keep_alive| keep_alive.bound()));
    let client = Client {
      host_key: options.host_key,
      switch: self.switch.clone(),
      asks: self.asks.clone(),
      shared: self.shared.clone(),
    };
    let mut handle = match client::connect_stream(Arc::new(config), transport, client).await {
      Ok(handle) => handle,
      Err(error) => {
        return Err(match self.switch.ended().await {
          End::Gone => self.shared.explain(error),
          end => end.into_error(&self.shared.phase()),
        });
      }
    };
    {
      let mut facts = self.shared.facts();
      facts.phase = Phase::Login;
      facts.hello = None;
    }
    let method = self.prove(&mut handle, &options.username, proofs, options.algorithms.takes_ssh_rsa()).await?;
    let info = {
      let mut facts = self.shared.facts();
      facts.phase = Phase::Session;
      match (facts.host_key.clone(), facts.algorithms.clone()) {
        (Some(host_key), Some(algorithms)) => SessionInfo {
          remote_address: opened.address,
          host_key,
          auth_method: method,
          algorithms,
          banner: Some(std::mem::take(&mut facts.banner)).filter(|banner| !banner.is_empty()),
        },
        // russh gives both before a handshake is done.
        _ => return Err(SshError::new(SshErrorCode::Protocol, "The SSH handshake gave no host key")),
      }
    };
    Ok(Session {
      guard: Arc::new(SessionGuard {
        info,
        link: Link {
          switch: self.switch.clone(),
          handle: Arc::new(handle),
          open_timeout: options.open_timeout,
          stderr_wait: options.stderr_wait,
          wait_for_killed: options.wait_for_killed,
          killed_linger: options.killed_linger,
          shared: self.shared.clone(),
        },
      }),
    })
  }

  /// Gives the server each of `proofs` in turn, until it is satisfied. After
  /// a partial success the next one continues; after a refusal it is another
  /// try.
  async fn prove(
    &self,
    handle: &mut client::Handle<Client>,
    username: &str,
    proofs: Vec<Proof>,
    takes_ssh_rsa: bool,
  ) -> Result<AuthMethod, SshError> {
    let mut left: Option<Vec<String>> = None;
    for (entry, proof) in proofs.into_iter().enumerate() {
      let (method, verdict) = match proof {
        Proof::None => (AuthMethod::None, handle.authenticate_none(username).await.map(Verdict::from)),
        Proof::Password(password) => {
          (AuthMethod::Password, handle.authenticate_password(username, password.as_str()).await.map(Verdict::from))
        }
        Proof::Key(key) => {
          let proved = prove_key(handle, username, key, takes_ssh_rsa).await;
          let verdict = match proved {
            Err(SignFailure::Key) => {
              let text = format!("{}: the private key cannot sign: its numbers do not fit", self.shared.phase());
              return Err(SshError::key(KeyProblem::Format, text));
            }
            Err(SignFailure::Russh(error)) => Err(error),
            Ok(verdict) => Ok(verdict),
          };
          (AuthMethod::PublicKey, verdict)
        }
        Proof::KeyboardInteractive => {
          (AuthMethod::KeyboardInteractive, self.prove_interactively(handle, username, entry).await?)
        }
      };
      match verdict {
        Ok(Verdict::Accepted) => return Ok(method),
        Ok(Verdict::Skipped) => {}
        Ok(Verdict::Refused { methods, partial }) if partial || !methods.is_empty() => {
          left = Some(methods.iter().map(String::from).collect());
        }
        // A refusal without methods is a server that takes no other login,
        // or a connection that was lost. An error is the second. Which one
        // it was comes with the end of the session.
        Ok(Verdict::Refused { .. }) | Err(_) => {
          return Err(self.switch.ended().await.into_error(&self.shared.phase()));
        }
      }
    }
    let phase = self.shared.phase();
    Err(match left {
      Some(methods) => {
        let list = if methods.is_empty() { "nothing else".to_string() } else { clip(&methods.join(", ")) };
        SshError::auth(format!("{phase}: refused, the server still accepts: {list}"), Some(methods))
      }
      None => SshError::auth(
        format!(
          "{phase}: the server takes an RSA key only with SHA-1 (ssh-rsa), which algorithms.hostKeys does not list"
        ),
        None,
      ),
    })
  }

  async fn prove_interactively(
    &self,
    handle: &mut client::Handle<Client>,
    username: &str,
    entry: usize,
  ) -> Result<Result<Verdict, russh::Error>, SshError> {
    let mut response = handle.authenticate_keyboard_interactive_start(username, None).await;
    loop {
      let challenge = match response {
        Err(error) => return Ok(Err(error)),
        Ok(KeyboardInteractiveAuthResponse::Success) => return Ok(Ok(Verdict::Accepted)),
        Ok(KeyboardInteractiveAuthResponse::Failure { remaining_methods, partial_success }) => {
          return Ok(Ok(Verdict::Refused { methods: remaining_methods, partial: partial_success }));
        }
        Ok(KeyboardInteractiveAuthResponse::InfoRequest { name, instructions, prompts }) => Challenge {
          entry,
          name,
          instructions,
          prompts: prompts.into_iter().map(|prompt| Prompt { text: prompt.prompt, echo: prompt.echo }).collect(),
        },
      };
      let refused = |text: &str| SshError::auth(format!("{}: keyboard-interactive: {text}", self.shared.phase()), None);
      let mut answers = Vec::new();
      // OpenSSH with PAM sends an empty request after the password.
      let says_something =
        !(challenge.prompts.is_empty() && challenge.name.is_empty() && challenge.instructions.is_empty());
      if says_something {
        let asked = self.asks.ask(|answer| Step::Challenge(challenge.clone(), answer)).await;
        let given = asked.map_err(|end| end.into_error(&self.shared.phase()))?;
        answers = given.ok_or_else(|| refused("no answer was given"))?;
        challenge.check(&answers).map_err(|error| refused(&error))?;
        if challenge.prompts.is_empty() {
          answers.clear();
        }
      }
      response = handle.authenticate_keyboard_interactive_respond(answers).await;
    }
  }
}

async fn read_proofs(auth: Vec<Auth>) -> Result<Vec<Proof>, SshError> {
  let mut proofs = Vec::with_capacity(auth.len());
  for entry in auth {
    proofs.push(match entry {
      Auth::None => Proof::None,
      Auth::Password(password) => Proof::Password(password),
      Auth::Key { text, passphrase } => Proof::Key(Arc::new(read_private_key(text, passphrase).await?)),
      Auth::KeyboardInteractive => Proof::KeyboardInteractive,
    });
  }
  Ok(proofs)
}

async fn prove_key(
  handle: &mut client::Handle<Client>,
  username: &str,
  key: Arc<PrivateKey>,
  takes_ssh_rsa: bool,
) -> Result<Verdict, SignFailure> {
  let mut hash = None;
  if matches!(key.algorithm(), Algorithm::Rsa { .. }) {
    hash = match handle.best_supported_rsa_hash().await? {
      // The server does not say: every one of the last ten years has it.
      None => Some(HashAlg::Sha512),
      Some(None) if !takes_ssh_rsa => return Ok(Verdict::Skipped),
      Some(hash) => hash,
    };
  }
  let public = key.public_key().clone();
  let result = handle.authenticate_publickey_with(username, public, hash, &mut PoolSigner(key)).await?;
  Ok(result.into())
}

/// Why a login with a key gave no answer.
enum SignFailure {
  Russh(russh::Error),
  /// The key gave no signature. The session goes on.
  Key,
}

impl From<russh::Error> for SignFailure {
  fn from(error: russh::Error) -> SignFailure {
    SignFailure::Russh(error)
  }
}

impl From<russh::SendError> for SignFailure {
  fn from(_: russh::SendError) -> SignFailure {
    SignFailure::Russh(russh::Error::SendError)
  }
}

/// Signs on the blocking pool. russh's own signature runs in its loop, and a
/// large RSA key would hold up every connection of the I/O runtime.
struct PoolSigner(Arc<PrivateKey>);

impl russh::Signer for PoolSigner {
  type Error = SignFailure;

  /// Gives `data` back with the signature at its end, as one string.
  async fn auth_sign(
    &mut self,
    _key: &AgentIdentity,
    hash: Option<HashAlg>,
    mut data: Vec<u8>,
  ) -> Result<Vec<u8>, SignFailure> {
    let key = self.0.clone();
    let signed = io_runtime::handle().spawn_blocking(move || {
      let signature = sign(&key, hash, &data)?;
      signature.encode_prefixed(&mut data)?;
      Ok::<_, ssh_key::Error>(data)
    });
    signed.await.map_err(|_| SignFailure::Key)?.map_err(|_| SignFailure::Key)
  }
}

/// The fingerprint of each key that signed, and the thread it did so on.
#[cfg(test)]
pub(crate) static SIGNED_ON: Mutex<Vec<(String, std::thread::ThreadId)>> = Mutex::new(Vec::new());

/// `hash`: for an RSA key, where `None` is SHA-1.
fn sign(key: &PrivateKey, hash: Option<HashAlg>, data: &[u8]) -> Result<Signature, ssh_key::Error> {
  #[cfg(test)]
  SIGNED_ON
    .lock()
    .unwrap_or_else(PoisonError::into_inner)
    .push((key.fingerprint(HashAlg::Sha256).to_string(), std::thread::current().id()));
  Ok(match key.key_data() {
    KeypairData::Rsa(key) => (key, hash).try_sign(data)?,
    key => key.try_sign(data)?,
  })
}

fn config(options: &ConnectOptions) -> Result<client::Config, SshError> {
  // The struct is non-exhaustive, so it is filled in field by field.
  let mut config = client::Config::default();
  config.client_id = SshId::Standard(SSH_CLIENT_ID.into());
  config.window_size = SSH_WINDOW_BYTES;
  config.maximum_packet_size = SSH_MAX_PACKET_BYTES;
  config.channel_buffer_size = SSH_CHANNEL_SLOTS;
  config.max_channels = SERVER_CHANNELS_MAX;
  config.preferred = options.algorithms.preferred().map_err(|error| SshError::new(SshErrorCode::Protocol, error))?;
  // It would count the time the app's own functions take.
  config.inactivity_timeout = None;
  config.keepalive_interval = options.keep_alive.map(|keep_alive| keep_alive.interval);
  // russh takes 0 as "never", which `KeepAlive` cannot hold.
  config.keepalive_max = options.keep_alive.map_or(0, |keep_alive| keep_alive.max_missed as usize);
  Ok(config)
}

// ---- What russh calls ------------------------------------------------------------

/// russh's error, or forge's own from a callback.
#[derive(Debug)]
pub(crate) enum Failure {
  Russh(russh::Error),
  Ssh(SshError),
}

impl From<russh::Error> for Failure {
  fn from(error: russh::Error) -> Failure {
    Failure::Russh(error)
  }
}

/// forge's side of russh's loop. russh drops it when the loop ends.
pub(crate) struct Client {
  host_key: HostKeyCheck,
  switch: Switch,
  asks: Asks,
  shared: Arc<Shared>,
}

impl Drop for Client {
  fn drop(&mut self) {
    // Whatever ended the loop, nobody waits for it from here on.
    self.switch.trip(End::Gone);
  }
}

impl Client {
  /// A report of a program's end that came a second time ends the session.
  fn reported(&self, reported: Result<(), &str>) -> Result<(), Failure> {
    let broken = |text| SshError::new(SshErrorCode::Protocol, format!("{}: {text}", self.shared.phase()));
    reported.map_err(|text| Failure::Ssh(broken(text)))
  }

  /// The key the server proved to hold.
  fn presented(&self, key: &PublicKeyOrCertificate) -> Result<HostKey, SshError> {
    match key {
      PublicKeyOrCertificate::PublicKey { key, .. } => HostKey::of(key),
      PublicKeyOrCertificate::Certificate(_) => {
        Err(SshError::host_key(format!("{}: the server presents a certificate, not a key", self.shared.phase()), None))
      }
    }
  }
}

impl client::Handler for Client {
  type Error = Failure;

  /// russh verified the server's signature before this. The wait for the app
  /// stops russh's loop, so it ends with the switch.
  async fn check_server_key(&mut self, key: &PublicKeyOrCertificate) -> Result<bool, Failure> {
    let key = self.presented(key).map_err(Failure::Ssh)?;
    let accepted = match &self.host_key {
      HostKeyCheck::Pins(pins) => pins.iter().any(|pin| pin.matches(&key)),
      HostKeyCheck::Ask => {
        let asked = self.asks.ask(|answer| Step::HostKey(key.clone(), answer)).await;
        asked.map_err(|end| Failure::Ssh(end.into_error(&self.shared.phase())))?.unwrap_or(false)
      }
    };
    if !accepted {
      let text =
        format!("{}: the host key {} ({}) is not accepted", self.shared.phase(), key.fingerprint, key.key_type);
      return Err(Failure::Ssh(SshError::host_key(text, Some(key))));
    }
    self.shared.facts().host_key = Some(key);
    Ok(true)
  }

  /// The same key again, as russh's own rule; the error here says which one
  /// came instead.
  async fn check_server_key_rekey(&mut self, key: RekeyServerKey<'_>) -> Result<bool, Failure> {
    if key.presented == key.previous {
      return Ok(true);
    }
    let presented = self.presented(key.presented).map_err(Failure::Ssh)?;
    let text = format!(
      "{}: the server changed its host key to {} ({})",
      self.shared.phase(),
      presented.fingerprint,
      presented.key_type
    );
    Err(Failure::Ssh(SshError::host_key(text, Some(presented))))
  }

  async fn kex_done(
    &mut self,
    _shared_secret: Option<&[u8]>,
    names: &Names,
    _session: &mut client::Session,
  ) -> Result<(), Failure> {
    // The first exchange: a rekey can end in others, which nobody asked for.
    self.shared.facts().algorithms.get_or_insert_with(|| NegotiatedAlgorithms::from_russh(names));
    Ok(())
  }

  async fn auth_banner(&mut self, banner: &str, _session: &mut client::Session) -> Result<(), Failure> {
    let mut facts = self.shared.facts();
    let room = SSH_BANNER_MAX_BYTES.saturating_sub(facts.banner.len());
    facts.banner.push_str(&banner[..banner.floor_char_boundary(room)]);
    Ok(())
  }

  async fn exit_status(&mut self, id: ChannelId, code: u32, _session: &mut client::Session) -> Result<(), Failure> {
    self.reported(self.shared.channels.exit_status(id, code))
  }

  async fn exit_signal(
    &mut self,
    id: ChannelId,
    signal: Sig,
    _core_dumped: bool,
    _message: &str,
    _language: &str,
    _session: &mut client::Session,
  ) -> Result<(), Failure> {
    self.reported(self.shared.channels.exit_signal(id, &signal))
  }

  async fn window_adjusted(
    &mut self,
    id: ChannelId,
    _window: u32,
    _session: &mut client::Session,
  ) -> Result<(), Failure> {
    self.shared.channels.window_adjusted(id);
    Ok(())
  }

  async fn channel_close(&mut self, id: ChannelId, _session: &mut client::Session) -> Result<(), Failure> {
    self.shared.channels.closed(id);
    Ok(())
  }

  async fn channel_open_failure(
    &mut self,
    _id: ChannelId,
    reason: ChannelOpenFailure,
    text: &str,
    _language: &str,
    _session: &mut client::Session,
  ) -> Result<(), Failure> {
    self.shared.channels.refused(reason, text);
    Ok(())
  }

  async fn disconnected(&mut self, reason: DisconnectReason<Failure>) -> Result<(), Failure> {
    let phase = self.shared.phase();
    self.switch.trip(match reason {
      DisconnectReason::ReceivedDisconnect(info) => End::Failed(SshError::new(
        SshErrorCode::Disconnected,
        format!("{phase}: the server ended the session: {}", clip(&info.message)),
      )),
      DisconnectReason::Error(Failure::Russh(russh::Error::KeepaliveTimeout)) => End::KeepAlive,
      DisconnectReason::Error(failure) => End::Failed(self.shared.explain(failure)),
    });
    Ok(())
  }

  // An app's session has no use for a channel that the server opens, and
  // russh's default for some of them was to take it.

  async fn should_accept_unknown_server_channel(&mut self, _id: ChannelId, _channel_type: &str) -> bool {
    false
  }

  async fn server_channel_open_unknown(
    &mut self,
    _channel: Channel<client::Msg>,
    reply: client::ChannelOpenHandle,
    _session: &mut client::Session,
  ) -> Result<(), Failure> {
    refuse(reply).await
  }

  async fn server_channel_open_session(
    &mut self,
    _channel: Channel<client::Msg>,
    reply: client::ChannelOpenHandle,
    _session: &mut client::Session,
  ) -> Result<(), Failure> {
    refuse(reply).await
  }

  async fn server_channel_open_agent_forward(
    &mut self,
    _channel: Channel<client::Msg>,
    reply: client::ChannelOpenHandle,
    _session: &mut client::Session,
  ) -> Result<(), Failure> {
    refuse(reply).await
  }

  async fn server_channel_open_forwarded_tcpip(
    &mut self,
    _channel: Channel<client::Msg>,
    _connected_address: &str,
    _connected_port: u32,
    _originator_address: &str,
    _originator_port: u32,
    reply: client::ChannelOpenHandle,
    _session: &mut client::Session,
  ) -> Result<(), Failure> {
    refuse(reply).await
  }

  async fn server_channel_open_forwarded_streamlocal(
    &mut self,
    _channel: Channel<client::Msg>,
    _socket_path: &str,
    reply: client::ChannelOpenHandle,
    _session: &mut client::Session,
  ) -> Result<(), Failure> {
    refuse(reply).await
  }

  async fn server_channel_open_direct_tcpip(
    &mut self,
    _channel: Channel<client::Msg>,
    _host_to_connect: &str,
    _port_to_connect: u32,
    _originator_address: &str,
    _originator_port: u32,
    reply: client::ChannelOpenHandle,
    _session: &mut client::Session,
  ) -> Result<(), Failure> {
    refuse(reply).await
  }

  async fn server_channel_open_direct_streamlocal(
    &mut self,
    _channel: Channel<client::Msg>,
    _socket_path: &str,
    reply: client::ChannelOpenHandle,
    _session: &mut client::Session,
  ) -> Result<(), Failure> {
    refuse(reply).await
  }

  async fn server_channel_open_x11(
    &mut self,
    _channel: Channel<client::Msg>,
    _originator_address: &str,
    _originator_port: u32,
    reply: client::ChannelOpenHandle,
    _session: &mut client::Session,
  ) -> Result<(), Failure> {
    refuse(reply).await
  }
}

async fn refuse(reply: client::ChannelOpenHandle) -> Result<(), Failure> {
  reply.reject(ChannelOpenFailure::AdministrativelyProhibited).await;
  Ok(())
}

// ---- The session --------------------------------------------------------------------

/// What a login settled.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionInfo {
  /// `None` over a stream that is no socket of its own.
  pub remote_address: Option<SocketAddr>,
  pub host_key: HostKey,
  /// The last one that was needed.
  pub auth_method: AuthMethod,
  /// Of the first key exchange.
  pub algorithms: NegotiatedAlgorithms,
  /// The server's text before the login, cut at `SSH_BANNER_MAX_BYTES`.
  pub banner: Option<String>,
}

/// A session that is logged in. It closes when the last of its handles is
/// dropped.
pub struct Session {
  guard: Arc<SessionGuard>,
}

impl Session {
  pub fn info(&self) -> &SessionInfo {
    &self.guard.info
  }

  /// A command for the remote shell, which does not run yet.
  pub fn command(&self, line: &str, options: CommandOptions) -> Result<Command, String> {
    Command::new(self.guard.clone(), line, options)
  }

  /// Starts the user's shell, and resolves when it runs.
  pub fn shell(&self, options: ShellOptions) -> impl Future<Output = Result<Child, SshError>> + Send + 'static {
    channel::child(self.guard.clone(), Plan::new(Start::Shell, options))
  }

  /// Starts a program that the server knows by `name` ("sftp"), and resolves
  /// when it runs.
  pub fn subsystem(
    &self,
    name: &str,
    limits: UnreadLimits,
  ) -> Result<impl Future<Output = Result<Child, SshError>> + Send + 'static, String> {
    channel::check_subsystem(name)?;
    let options = ShellOptions::new(Vec::new(), None, limits)?;
    Ok(channel::child(self.guard.clone(), Plan::new(Start::Subsystem(name.to_string()), options)))
  }

  /// Lets the server connect to `host` (a name or an address, as the server
  /// knows it), and resolves when it is connected.
  pub fn connect(
    &self,
    host: &str,
    port: u16,
  ) -> Result<impl Future<Output = Result<ChannelStream, SshError>> + Send + 'static, String> {
    channel::check_host(host, port)?;
    let start = Start::Connect { host: host.to_string(), port };
    Ok(channel::connected(self.guard.clone(), start, peer_name(host, port)))
  }

  /// Ends the session: `closed()` resolves at once, and the socket closes
  /// after a goodbye that takes at most `SSH_CLOSE_GRACE_MS`. Signals that a
  /// program was sent before it go out first.
  pub fn close(&self) {
    self.guard.close();
  }

  /// Resolves when the session ended, with `None` after `close()`. It does
  /// not keep the session open.
  pub fn closed(&self) -> impl Future<Output = Option<SshError>> + Send + 'static {
    let ended = self.guard.link.switch.ended();
    let shared = self.guard.link.shared.clone();
    async move {
      match ended.await {
        End::Closed => None,
        end => Some(end.into_error(&shared.phase())),
      }
    }
  }

  #[cfg(test)]
  pub(crate) fn russh(&self) -> &Arc<client::Handle<Client>> {
    &self.guard.link.handle
  }

  #[cfg(test)]
  pub(crate) fn credit(&self) -> &std::sync::atomic::AtomicUsize {
    self.guard.link.switch.credit()
  }

  /// How many channels have a task, or are still known to have ended.
  #[cfg(test)]
  pub(crate) fn channels(&self) -> usize {
    self.guard.link.channels().count()
  }
}

/// Keeps a session open. Its drop does what `close()` does, so a host that
/// drops its handles ends its sessions.
pub(crate) struct SessionGuard {
  info: SessionInfo,
  link: Link,
}

/// What a channel needs of its session. It does not keep the session open.
#[derive(Clone)]
pub(crate) struct Link {
  pub(crate) switch: Switch,
  pub(crate) handle: Arc<client::Handle<Client>>,
  pub(crate) open_timeout: Duration,
  pub(crate) stderr_wait: Duration,
  pub(crate) wait_for_killed: Duration,
  pub(crate) killed_linger: Duration,
  shared: Arc<Shared>,
}

impl Link {
  pub(crate) fn channels(&self) -> &Channels {
    &self.shared.channels
  }

  pub(crate) fn phase(&self) -> String {
    self.shared.phase()
  }

  /// What a caller gets when the session ended.
  pub(crate) fn error(&self, end: End) -> SshError {
    end.into_error(&self.phase())
  }

  pub(crate) fn refused(&self, text: &str) -> SshError {
    SshError::new(SshErrorCode::Refused, format!("{}: {text}", self.phase()))
  }

  /// What an error of russh's means to a caller. One that says that the loop
  /// is gone has its reason in the switch.
  pub(crate) async fn explain(&self, error: russh::Error) -> SshError {
    match error {
      russh::Error::SendError | russh::Error::Disconnect => self.error(self.switch.ended().await),
      error => self.shared.explain(error.into()),
    }
  }

  pub(crate) async fn sent(&self, sent: Result<(), russh::Error>) -> Result<(), SshError> {
    match sent {
      Ok(()) => Ok(()),
      Err(error) => Err(self.explain(error).await),
    }
  }
}

impl SessionGuard {
  pub(crate) fn link(&self) -> &Link {
    &self.link
  }

  fn close(&self) {
    // The end below takes each channel's task away, also from signals that
    // it did not send yet.
    let channels = self.link.channels().states();
    if !self.link.switch.close() {
      return;
    }
    let (switch, handle) = (self.link.switch.clone(), self.link.handle.clone());
    io_runtime::handle().spawn(async move {
      let goodbye = async {
        for channel in &channels {
          channel.send_signals().await;
        }
        handle.disconnect(Disconnect::ByApplication, "", "").await.is_ok()
      };
      switch.linger(Duration::from_millis(SSH_CLOSE_GRACE_MS), goodbye).await;
    });
  }
}

impl Drop for SessionGuard {
  fn drop(&mut self) {
    self.close();
  }
}
