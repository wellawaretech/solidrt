use russh::{AlgorithmKind, ChannelOpenFailure, Error};

use crate::ssh::error::clip;
use crate::ssh::{SshError, SshErrorCode, SSH_MESSAGE_MAX_CHARS};

fn no_common(kind: AlgorithmKind) -> Error {
  Error::NoCommonAlgo { kind, ours: vec!["ours".into()], theirs: vec!["old-1".into(), "old-2".into()] }
}

#[test]
fn a_russh_error_has_the_code_of_the_table() {
  let closed = || std::io::Error::from(std::io::ErrorKind::ConnectionReset);
  for (error, code) in [
    (Error::UnknownKey, SshErrorCode::HostKey),
    (Error::WrongServerSig, SshErrorCode::HostKey),
    (no_common(AlgorithmKind::Cipher), SshErrorCode::Algorithms),
    (Error::NoAuthMethod, SshErrorCode::Auth),
    (Error::Disconnect, SshErrorCode::Disconnected),
    (Error::HUP, SshErrorCode::Disconnected),
    (Error::IO(closed()), SshErrorCode::Disconnected),
    (Error::SendError, SshErrorCode::Disconnected),
    (Error::RecvError, SshErrorCode::Disconnected),
    (Error::KeepaliveTimeout, SshErrorCode::Disconnected),
    (Error::ChannelOpenFailure(ChannelOpenFailure::ConnectFailed), SshErrorCode::Refused),
    (Error::RequestDenied, SshErrorCode::Refused),
    (Error::PacketAuth, SshErrorCode::Protocol),
    (Error::Inconsistent, SshErrorCode::Protocol),
  ] {
    let mapped = SshError::from_russh("SSH handshake", None, &error);
    assert_eq!(mapped.code, code, "{error:?}");
    assert!(mapped.message.starts_with("SSH handshake: "), "{mapped}");
  }
}

#[test]
fn no_common_algorithm_names_the_servers_list() {
  let types = ["ssh-rsa".to_string()];
  let error = SshError::from_russh("SSH handshake", Some(&types), &no_common(AlgorithmKind::Mac));
  assert_eq!(error.server_algorithms, Some(vec!["old-1".to_string(), "old-2".to_string()]));
  assert!(error.message.contains("no MAC algorithm in common") && error.message.contains("old-1, old-2"), "{error}");
}

#[test]
fn a_server_without_a_key_of_a_pinned_type_is_not_the_pinned_one() {
  let error = Error::NoCommonAlgo {
    kind: AlgorithmKind::Key,
    ours: vec!["ours".into()],
    theirs: vec!["ssh-ed25519".into(), "ssh-rsa".into()],
  };
  let mapped = |pinned: &str| SshError::from_russh("SSH handshake", Some(&[pinned.to_string()]), &error);
  let other = mapped("ecdsa-sha2-nistp256");
  assert_eq!((other.code, other.host_key), (SshErrorCode::HostKey, None));
  // It has an RSA key, and signs with it in a way that was not offered.
  let old = mapped("ssh-rsa");
  assert_eq!(old.code, SshErrorCode::Algorithms);
  assert_eq!(old.server_algorithms, Some(vec!["ssh-ed25519".to_string(), "ssh-rsa".to_string()]));
  assert_eq!(SshError::from_russh("SSH handshake", None, &error).code, SshErrorCode::Algorithms);
}

#[test]
fn a_stream_that_ends_reads_as_a_closed_connection() {
  for error in [Error::IO(std::io::ErrorKind::UnexpectedEof.into()), Error::HUP, Error::SendError] {
    let mapped = SshError::from_russh("SSH session with a:22", None, &error);
    assert_eq!(mapped.message, "SSH session with a:22: the connection was closed");
  }
}

#[test]
fn the_servers_text_is_cut_and_stays_on_one_line() {
  assert_eq!(clip("a\r\nb\u{1b}[0m"), "a  b [0m");
  let long = clip(&"x".repeat(SSH_MESSAGE_MAX_CHARS + 1));
  assert_eq!(long.len(), SSH_MESSAGE_MAX_CHARS + 3);
  assert_eq!(clip(&"x".repeat(SSH_MESSAGE_MAX_CHARS)).len(), SSH_MESSAGE_MAX_CHARS);
}
