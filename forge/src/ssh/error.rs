//! What goes wrong with an SSH session, as an app can act on it.

use std::io::ErrorKind;

use russh::AlgorithmKind;

use super::algorithms::key_type_of;
use super::keys::HostKey;
use super::SSH_MESSAGE_MAX_CHARS;
use crate::value::Value;

/// What a server puts in its key exchange list to say it knows an extension.
const KEX_SERVER_MARKERS: [&str; 2] = ["ext-info-s", "kex-strict-s-v00@openssh.com"];

/// Whichever way the other side went.
pub(super) const CONNECTION_CLOSED: &str = "the connection was closed";

/// The kind of an `SshError`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SshErrorCode {
  /// The name lookup or the TCP connection failed.
  Unreachable,
  /// No answer in the time the caller gave.
  Timeout,
  /// The server is not the one that was pinned, or was refused.
  HostKey,
  /// The two sides have no algorithm of one class in common.
  Algorithms,
  /// A private key that does not read.
  Key,
  /// The server refused every login that was tried.
  Auth,
  /// The server broke the protocol.
  Protocol,
  /// The connection was lost, or the server ended it.
  Disconnected,
  /// The server refused a channel or a request.
  Refused,
}

impl SshErrorCode {
  pub fn as_str(self) -> &'static str {
    match self {
      SshErrorCode::Unreachable => "unreachable",
      SshErrorCode::Timeout => "timeout",
      SshErrorCode::HostKey => "host-key",
      SshErrorCode::Algorithms => "algorithms",
      SshErrorCode::Key => "key",
      SshErrorCode::Auth => "auth",
      SshErrorCode::Protocol => "protocol",
      SshErrorCode::Disconnected => "disconnected",
      SshErrorCode::Refused => "refused",
    }
  }
}

/// Why a private key does not read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyProblem {
  /// It is encrypted and there is no passphrase.
  Encrypted,
  /// The passphrase is not the right one.
  Passphrase,
  /// The text is no private key, or one of a kind forge does not read.
  Format,
}

impl KeyProblem {
  pub fn as_str(self) -> &'static str {
    match self {
      KeyProblem::Encrypted => "encrypted",
      KeyProblem::Passphrase => "passphrase",
      KeyProblem::Format => "format",
    }
  }
}

/// A failure of an SSH session. The message names the phase and may quote
/// the server, cut at `SSH_MESSAGE_MAX_CHARS`; it never holds a password, a
/// passphrase or key text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SshError {
  pub code: SshErrorCode,
  pub message: String,
  /// With `Auth`: the methods the server still accepts, empty when it ended
  /// the login. `None` when it ended without a refusal of the server.
  pub auth_methods: Option<Vec<String>>,
  /// With `HostKey`: the key the server presented. `None` when it presented
  /// none it could prove, or none of a pinned type.
  pub host_key: Option<Box<HostKey>>,
  /// With `Algorithms`: the server's list for the class with no match.
  pub server_algorithms: Option<Vec<String>>,
  /// With `Key`: what is wrong with it.
  pub key_problem: Option<KeyProblem>,
}

impl std::fmt::Display for SshError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str(&self.message)
  }
}

impl std::error::Error for SshError {}

/// `{ code, message }`, and `authMethods`, `hostKey`, `serverAlgorithms` and
/// `keyProblem` where the error has them.
impl From<SshError> for Value {
  fn from(error: SshError) -> Value {
    let mut fields = vec![("code", Value::from(error.code.as_str())), ("message", Value::from(error.message))];
    if let Some(methods) = error.auth_methods {
      fields.push(("authMethods", Value::list(methods)));
    }
    if let Some(key) = error.host_key {
      fields.push(("hostKey", Value::from(*key)));
    }
    if let Some(algorithms) = error.server_algorithms {
      fields.push(("serverAlgorithms", Value::list(algorithms)));
    }
    if let Some(problem) = error.key_problem {
      fields.push(("keyProblem", Value::from(problem.as_str())));
    }
    Value::map(fields)
  }
}

impl SshError {
  pub(crate) fn new(code: SshErrorCode, message: impl Into<String>) -> SshError {
    SshError {
      code,
      message: message.into(),
      auth_methods: None,
      host_key: None,
      server_algorithms: None,
      key_problem: None,
    }
  }

  pub(crate) fn key(problem: KeyProblem, message: impl Into<String>) -> SshError {
    SshError { key_problem: Some(problem), ..SshError::new(SshErrorCode::Key, message) }
  }

  pub(crate) fn host_key(message: impl Into<String>, presented: Option<HostKey>) -> SshError {
    SshError { host_key: presented.map(Box::new), ..SshError::new(SshErrorCode::HostKey, message) }
  }

  pub(crate) fn auth(message: impl Into<String>, methods: Option<Vec<String>>) -> SshError {
    SshError { auth_methods: methods, ..SshError::new(SshErrorCode::Auth, message) }
  }

  /// What failed a stream of a channel. Not for a stderr that can overflow:
  /// its `StderrOverflow` is no error of the session.
  pub(crate) fn from_stream(error: std::io::Error) -> SshError {
    match error.downcast::<SshError>() {
      Ok(error) => error,
      Err(error) => SshError::new(SshErrorCode::Protocol, error.to_string()),
    }
  }

  /// What `error` of russh means during `phase` ("SSH handshake with
  /// 10.0.0.2:22"). `pinned_types`: only algorithms of these key types were
  /// offered. A server that names none of them is not the pinned one; one
  /// that does has the key, and signs with it in a way that was not offered.
  pub(crate) fn from_russh(phase: &str, pinned_types: Option<&[String]>, error: &russh::Error) -> SshError {
    use russh::Error as E;
    let code = match error {
      E::NoCommonAlgo { kind: AlgorithmKind::Key, theirs, .. }
        if pinned_types
          .is_some_and(|types| !theirs.iter().any(|name| types.iter().any(|pinned| pinned == key_type_of(name)))) =>
      {
        return SshError::host_key(format!("{phase}: the server has no key of a pinned type"), None);
      }
      E::NoCommonAlgo { kind, theirs, .. } => {
        let class = match kind {
          AlgorithmKind::Kex => "key exchange",
          AlgorithmKind::Key => "host key",
          AlgorithmKind::Cipher => "cipher",
          AlgorithmKind::Mac => "MAC",
          AlgorithmKind::Compression => "compression",
        };
        // The markers of a server's key exchange list are no algorithms.
        let theirs: Vec<String> =
          theirs.iter().filter(|name| !KEX_SERVER_MARKERS.contains(&name.as_str())).cloned().collect();
        let offered = clip(&theirs.join(", "));
        return SshError {
          server_algorithms: Some(theirs),
          ..SshError::new(
            SshErrorCode::Algorithms,
            format!("{phase}: no {class} algorithm in common, the server offers: {offered}"),
          )
        };
      }
      E::WrongServerSig => {
        return SshError::host_key(format!("{phase}: the server cannot prove that the host key is its own"), None);
      }
      // A key that changed on a rekey; the handler answers with the key
      // itself wherever it sees one.
      E::UnknownKey => return SshError::host_key(format!("{phase}: the host key is not accepted"), None),
      E::NoAuthMethod => {
        return SshError::auth(format!("{phase}: the server accepts no other login"), Some(Vec::new()));
      }
      E::Disconnect
      | E::HUP
      | E::IO(_)
      | E::SendError
      | E::RecvError
      | E::KeepaliveTimeout
      | E::InactivityTimeout
      | E::ConnectionTimeout => SshErrorCode::Disconnected,
      E::ChannelOpenFailure(_) | E::RequestDenied => SshErrorCode::Refused,
      _ => SshErrorCode::Protocol,
    };
    let text = match error {
      E::Disconnect | E::HUP | E::SendError | E::RecvError => CONNECTION_CLOSED.to_string(),
      // The stream ended without a goodbye. Its own text ("early eof") is
      // for a programmer.
      E::IO(error) if error.kind() == ErrorKind::UnexpectedEof => CONNECTION_CLOSED.to_string(),
      other => clip(&other.to_string()),
    };
    SshError::new(code, format!("{phase}: {text}"))
  }
}

/// `text` of the server for a message: at most `SSH_MESSAGE_MAX_CHARS`, on
/// one line.
pub(crate) fn clip(text: &str) -> String {
  let mut clipped: String =
    text.chars().take(SSH_MESSAGE_MAX_CHARS).map(|c| if c.is_control() { ' ' } else { c }).collect();
  if text.chars().nth(SSH_MESSAGE_MAX_CHARS).is_some() {
    clipped.push_str("...");
  }
  clipped
}
