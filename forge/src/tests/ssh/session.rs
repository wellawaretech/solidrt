use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use aws_lc_rs::signature::{Ed25519KeyPair, KeyPair};
use base64::engine::general_purpose::STANDARD_NO_PAD;
use base64::Engine;
use russh::keys::ssh_key::private::{KeypairData, RsaKeypair, RsaPrivateKey};
use russh::keys::ssh_key::{LineEnding, Mpint};
use russh::keys::{decode_secret_key, PrivateKey};
use tokio::io::DuplexStream;
use tokio::net::TcpStream;
use tokio::sync::{oneshot, watch};
use tokio::task::JoinHandle;
use tokio_util::io::InspectReader;

use super::rekey_peer::RekeyPeer;
use super::{bytes, run, run_paused};
use crate::io_runtime;
use crate::ssh::client::{deadline, peer_name, start, Opened, SIGNED_ON};
use crate::ssh::test_server::{Fault, LoginRule, Round, ServerChannel, ServerOptions, TestServer};
use crate::ssh::transport::Duplex;
use crate::ssh::{
  connect, default_algorithms, generate_key, parse_private_key, AlgorithmChoice, Auth, AuthMethod, Carrier, Challenge,
  ChannelStream, Child, Command, CommandOptions, ConnectOptions, Connecting, HostKey, HostKeyCheck, HostKeyPin,
  KeepAlive, KeyProblem, KeyType, OutputError, Prompt, Session, ShellOptions, SshError, SshErrorCode, Step,
  UnreadLimits, SSH_BANNER_MAX_BYTES, SSH_CLOSE_GRACE_MS,
};
use crate::stream::ByteStream;

macro_rules! key {
  ($name:literal) => {
    include_str!(concat!("../data/ssh/", $name))
  };
}

/// The fingerprints of `ed25519_enc` and `rsa_pkcs1`.
const ED25519: &str = "SHA256:FbunwvIL0uK7KHE5YwoQaYbjO1YLqDu581hymTIT0CY";
const RSA: &str = "SHA256:gucH1Uu+4GYHfvx3IDDPBROlrloO6KJV9252zMa/MeI";

pub(super) const PASSWORD: &str = "the right password";
const WRONG: &str = "a wrong password";

const KEEPALIVE: Duration = Duration::from_millis(100);

/// A login that ends in a timeout has this long at first. A server that does
/// not answer keeps it to the end, one that does needs a small part of it.
const TIMEOUT: Duration = Duration::from_secs(3);

pub(super) fn server(options: ServerOptions) -> TestServer {
  let host_keys = if options.host_keys.is_empty() { vec![key!("ed25519_pkcs8").into()] } else { options.host_keys };
  TestServer::start(ServerOptions { host_keys, ..options }).expect("a test server")
}

pub(super) fn password_server() -> TestServer {
  server(ServerOptions { rules: vec![LoginRule::Password(PASSWORD.into())], ..Default::default() })
}

pub(super) fn password(text: &str) -> Auth {
  Auth::password(text.into())
}

pub(super) fn private_key(text: &str, passphrase: Option<&str>) -> Auth {
  Auth::key(text.into(), passphrase.map(str::to_string))
}

/// The pin of each key of `server`.
pub(super) fn pins(server: &TestServer) -> HostKeyCheck {
  let pin = |key: &HostKey| HostKeyPin::new(&key.fingerprint, None).expect("a pin");
  HostKeyCheck::Pins(server.host_keys().iter().map(pin).collect())
}

/// The pin of `key` with its type.
fn typed_pin(key: &HostKey) -> HostKeyCheck {
  HostKeyCheck::Pins(vec![HostKeyPin::new(&key.fingerprint, Some(&key.key_type)).expect("a pin")])
}

pub(super) fn options(auth: Vec<Auth>, host_key: HostKeyCheck) -> ConnectOptions {
  let mut options = ConnectOptions::new("someone", auth, host_key, AlgorithmChoice::default()).expect("the options");
  // The tests that mean a timeout set their own.
  options.timeout = super::TEST_MAX;
  options.open_timeout = super::TEST_MAX;
  options
}

pub(super) fn connect_to(address: SocketAddr, options: ConnectOptions) -> Connecting {
  connect(&address.ip().to_string(), address.port(), options)
}

/// The end of a login that asks the app nothing.
pub(super) async fn result(mut connecting: Connecting) -> Result<Session, SshError> {
  match connecting.next().await {
    Step::Done(result) => result,
    Step::HostKey(..) => panic!("the login asks for the host key"),
    Step::Challenge(challenge, _) => panic!("the login asks {challenge:?}"),
  }
}

async fn log_in(server: &TestServer, auth: Vec<Auth>) -> Result<Session, SshError> {
  result(connect_to(server.address(), options(auth, pins(server)))).await
}

pub(super) async fn session(server: &TestServer) -> Session {
  passed(log_in(server, vec![password(PASSWORD)]).await)
}

#[track_caller]
pub(super) fn passed(result: Result<Session, SshError>) -> Session {
  result.unwrap_or_else(|error| panic!("the login passes: {error}"))
}

#[track_caller]
pub(super) fn failed(result: Result<Session, SshError>, code: SshErrorCode) -> SshError {
  match result {
    Ok(_) => panic!("the login must fail with {}", code.as_str()),
    Err(error) => {
      assert_eq!(error.code, code, "{error}");
      error
    }
  }
}

pub(super) fn methods(error: &SshError) -> Vec<&str> {
  error.auth_methods.as_ref().expect("the server's methods").iter().map(String::as_str).collect()
}

fn list(names: &[&str]) -> Option<Vec<String>> {
  Some(names.iter().map(|name| name.to_string()).collect())
}

// ---- Logins --------------------------------------------------------------------

#[test]
fn a_session_says_what_was_agreed() {
  run(async {
    let server = password_server();
    let session = session(&server).await;
    let info = session.info();
    assert_eq!(info.remote_address, Some(server.address()));
    assert_eq!(info.host_key, server.host_keys()[0]);
    assert_eq!(info.auth_method, AuthMethod::Password);
    assert_eq!(info.banner, None);
    assert_eq!(info.algorithms.kex, default_algorithms().kex[0]);
    assert_eq!(info.algorithms.host_key, "ssh-ed25519");
    assert_eq!((&info.algorithms.mac_in, &info.algorithms.mac_out), (&None, &None));
    assert!(info.algorithms.strict_kex);
    assert_eq!(server.record().logins, ["password"]);
  });
}

#[test]
fn an_address_nobody_listens_on_is_unreachable() {
  run(async {
    // Bound and never listening, so nobody else gets the port meanwhile.
    let taken = tokio::net::TcpSocket::new_v4().expect("a socket");
    taken.bind(([127, 0, 0, 1], 0).into()).expect("a port");
    let address = taken.local_addr().expect("its address");
    let connecting = connect_to(address, options(vec![password(PASSWORD)], HostKeyCheck::Ask));
    let error = failed(result(connecting).await, SshErrorCode::Unreachable);
    assert!(error.message.contains(&address.to_string()), "{error}");
  });
}

#[test]
fn a_refused_login_names_what_the_server_still_takes() {
  run(async {
    let server = server(ServerOptions {
      rules: vec![LoginRule::Password(PASSWORD.into()), LoginRule::Key(ED25519.into())],
      ..Default::default()
    });
    let error = failed(log_in(&server, vec![password(WRONG)]).await, SshErrorCode::Auth);
    assert_eq!(methods(&error), ["password", "publickey"]);
    server.until(|record| record.open == 0).await;
    // The next entry is another try.
    let session = passed(log_in(&server, vec![Auth::None, password(WRONG), password(PASSWORD)]).await);
    assert_eq!(session.info().auth_method, AuthMethod::Password);
    assert_eq!(server.record().logins, ["password", "none", "password", "password"]);
  });
}

/// A refusal without methods looks the same as a lost connection in russh's
/// answer. Only the end of the session tells them apart.
#[test]
fn a_last_refusal_is_not_a_lost_connection() {
  run(async {
    let refuses = server(ServerOptions { fault: Some(Fault::NoOtherLogin), ..Default::default() });
    let error = failed(log_in(&refuses, vec![password(WRONG)]).await, SshErrorCode::Auth);
    assert!(methods(&error).is_empty(), "{error:?}");

    let hangs_up = server(ServerOptions { fault: Some(Fault::HangUpAtLogin), ..Default::default() });
    let error = failed(log_in(&hangs_up, vec![password(PASSWORD)]).await, SshErrorCode::Disconnected);
    assert_eq!(error.auth_methods, None);
    assert!(error.message.ends_with(": the connection was closed"), "{error}");
  });
}

#[test]
fn a_partial_success_goes_on_with_the_next_entry() {
  run(async {
    let server = server(ServerOptions {
      rules: vec![LoginRule::Password(PASSWORD.into()), LoginRule::Key(ED25519.into())],
      every_rule: true,
      ..Default::default()
    });
    let key = || private_key(key!("ed25519_enc"), Some("right"));
    let session = passed(log_in(&server, vec![password(PASSWORD), key()]).await);
    assert_eq!(session.info().auth_method, AuthMethod::PublicKey);
    let error = failed(log_in(&server, vec![password(PASSWORD)]).await, SshErrorCode::Auth);
    assert_eq!(methods(&error), ["publickey"]);
  });
}

#[test]
fn an_encrypted_key_logs_in_with_its_passphrase_only() {
  run(async {
    let server = server(ServerOptions { rules: vec![LoginRule::Key(ED25519.into())], ..Default::default() });
    for (passphrase, problem) in [(None, KeyProblem::Encrypted), (Some(WRONG), KeyProblem::Passphrase)] {
      let error = failed(log_in(&server, vec![private_key(key!("ed25519_enc"), passphrase)]).await, SshErrorCode::Key);
      assert_eq!(error.key_problem, Some(problem));
    }
    assert_eq!(server.record().connections, 0, "a bad key costs no connection");
    let session = passed(log_in(&server, vec![private_key(key!("ed25519_enc"), Some("right"))]).await);
    assert_eq!(session.info().auth_method, AuthMethod::PublicKey);
  });
}

#[test]
fn a_generated_key_logs_in() {
  run(async {
    for key_type in [KeyType::Ed25519, KeyType::EcdsaP256] {
      let key = generate_key(key_type, "").expect("a key");
      let server =
        server(ServerOptions { rules: vec![LoginRule::Key(key.info.fingerprint.clone())], ..Default::default() });
      let session = passed(log_in(&server, vec![private_key(&key.private_key, None)]).await);
      assert_eq!(session.info().auth_method, AuthMethod::PublicKey);
    }
  });
}

/// An RSA key signs with SHA-2. A server that takes only SHA-1 gets no
/// login, unless the app listed `ssh-rsa`.
#[test]
fn an_rsa_key_signs_with_sha1_only_when_the_app_lists_it() {
  run(async {
    let rules = || vec![LoginRule::Key(RSA.into())];
    let key = || vec![private_key(key!("rsa_pkcs1"), None)];
    let modern = server(ServerOptions { rules: rules(), ..Default::default() });
    passed(log_in(&modern, key()).await);
    assert_eq!(modern.record().logins.last().map(String::as_str), Some("publickey rsa-sha2-512"));

    // The server's list of host keys is also what it takes from a client.
    let algorithms = AlgorithmChoice { host_keys: list(&["ssh-ed25519", "ssh-rsa"]), ..Default::default() };
    let old = server(ServerOptions { rules: rules(), algorithms: algorithms.clone(), ..Default::default() });
    let error = failed(log_in(&old, key()).await, SshErrorCode::Auth);
    assert!(error.auth_methods.is_none() && error.message.contains("SHA-1"), "{error:?}");
    assert!(old.record().logins.is_empty());

    // A pin of the server's type takes nothing from what the user's key may do.
    for host_key in [pins(&old), typed_pin(&old.host_keys()[0])] {
      let mut listed = ConnectOptions::new("someone", key(), host_key, algorithms.clone()).expect("the options");
      listed.timeout = super::TEST_MAX;
      passed(result(connect_to(old.address(), listed)).await);
    }
    assert_eq!(old.record().logins, ["publickey offer", "publickey ssh-rsa", "publickey offer", "publickey ssh-rsa"]);
  });
}

/// A signature takes up to 80 ms with the largest key, and every connection
/// of the process is on the I/O thread.
#[test]
fn a_signature_is_not_made_on_the_io_thread() {
  run(async {
    let io_thread = io_runtime::handle().spawn(async { std::thread::current().id() }).await.expect("its thread");
    let generated = generate_key(KeyType::Ed25519, "").expect("a key").private_key;
    for key in [generated.as_str(), key!("rsa_8192")] {
      let fingerprint = parse_private_key(key.into(), None).await.expect("a key").fingerprint;
      let server = server(ServerOptions { rules: vec![LoginRule::Key(fingerprint.clone())], ..Default::default() });
      passed(log_in(&server, vec![private_key(key, None)]).await);
      let signed = SIGNED_ON.lock().unwrap_or_else(PoisonError::into_inner).clone();
      let threads: Vec<_> = signed.iter().filter(|(key, _)| *key == fingerprint).map(|(_, thread)| *thread).collect();
      assert_eq!(threads.len(), 1, "the login signs once");
      assert_ne!(threads[0], io_thread);
    }
  });
}

/// An OpenSSH key holds the numbers as they are, and nothing looks at them
/// before the signature.
#[test]
fn a_key_that_cannot_sign_is_a_bad_key() {
  run(async {
    let key = decode_secret_key(key!("rsa_pkcs1"), None).expect("a key");
    let KeypairData::Rsa(pair) = key.key_data() else { panic!("an RSA key") };
    let one = Mpint::from_bytes(&[1]).expect("a number");
    let numbers = pair.private();
    let private = RsaPrivateKey::new(one, numbers.iqmp().clone(), numbers.p().clone(), numbers.q().clone())
      .and_then(|private| RsaKeypair::new(pair.public().clone(), private))
      .expect("the numbers are not looked at");
    let key = PrivateKey::from(private).to_openssh(LineEnding::LF).expect("the key encodes");
    let server = server(ServerOptions { rules: vec![LoginRule::Key(RSA.into())], ..Default::default() });
    let error = failed(log_in(&server, vec![private_key(&key, None)]).await, SshErrorCode::Key);
    assert_eq!(error.key_problem, Some(KeyProblem::Format));
    assert!(error.message.contains("cannot sign"), "{error}");
    server.until(|record| record.open == 0).await;
  });
}

#[test]
fn nothing_comes_after_the_last_step() {
  run(async {
    let server = password_server();
    let mut connecting = connect_to(server.address(), options(vec![password(PASSWORD)], pins(&server)));
    let Step::Done(session) = connecting.next().await else { panic!("the login asks something") };
    let session = passed(session);
    // The session is open, and holds what the steps came over.
    for _ in 0..2 {
      let Step::Done(result) = connecting.next().await else { panic!("a step after the last one") };
      failed(result, SshErrorCode::Protocol);
    }
    drop(connecting);
    session.russh().send_ping().await.expect("the session goes on");
  });
}

fn interactive_server() -> TestServer {
  let round = |name: &str, instructions: &str, prompts: &[(&str, bool)], answers: &[&str]| Round {
    name: name.into(),
    instructions: instructions.into(),
    prompts: prompts.iter().map(|(text, echo)| (text.to_string(), *echo)).collect(),
    answers: answers.iter().map(|answer| answer.to_string()).collect(),
  };
  server(ServerOptions {
    rules: vec![LoginRule::Interactive(vec![
      round("Token", "Two questions", &[("Name: ", true), ("Code: ", false)], &["me", "123456"]),
      round("", "Your password expires soon", &[], &[]),
      // What OpenSSH with PAM sends after the password.
      round("", "", &[], &[]),
    ])],
    ..Default::default()
  })
}

/// Logs in to `interactive_server`, with `answers` to its first round.
/// Returns what the app was asked.
async fn answer(server: &TestServer, answers: &[&str]) -> (Vec<Challenge>, Result<Session, SshError>) {
  let mut connecting = connect_to(server.address(), options(vec![Auth::KeyboardInteractive], pins(server)));
  let mut asked = Vec::new();
  loop {
    match connecting.next().await {
      Step::Challenge(challenge, answer) => {
        // The answer to a text without prompts is not used.
        answer.give(answers.iter().map(|text| text.to_string()).collect());
        asked.push(challenge);
      }
      Step::HostKey(..) => panic!("the login asks for the host key"),
      Step::Done(result) => return (asked, result),
    }
  }
}

#[test]
fn the_app_answers_a_keyboard_interactive_server() {
  run(async {
    let server = interactive_server();
    let (asked, result) = answer(&server, &["me", "123456"]).await;
    assert_eq!(passed(result).info().auth_method, AuthMethod::KeyboardInteractive);
    let prompt = |text: &str, echo| Prompt { text: text.into(), echo };
    assert_eq!(
      asked,
      [
        Challenge {
          entry: 0,
          name: "Token".into(),
          instructions: "Two questions".into(),
          prompts: vec![prompt("Name: ", true), prompt("Code: ", false)],
        },
        Challenge { entry: 0, name: "".into(), instructions: "Your password expires soon".into(), prompts: vec![] },
      ]
    );

    let (asked, result) = answer(&server, &["me", "654321"]).await;
    let error = failed(result, SshErrorCode::Auth);
    assert_eq!((asked.len(), methods(&error)), (1, vec!["keyboard-interactive"]));

    let (_, result) = answer(&server, &["me"]).await;
    let error = failed(result, SshErrorCode::Auth);
    assert!(error.message.contains("2 answers, not 1"), "{error}");
  });
}

/// The user would type an answer that nobody takes any more.
#[test]
fn a_question_ends_with_the_connection() {
  run(async {
    let server = interactive_server();
    let auth = vec![password(WRONG), Auth::KeyboardInteractive];
    let mut connecting = connect_to(server.address(), options(auth, pins(&server)));
    let Step::Challenge(challenge, _answer) = connecting.next().await else { panic!("the questions come first") };
    assert_eq!(challenge.entry, 1);
    drop(server);
    failed(result(connecting).await, SshErrorCode::Disconnected);

    let server = password_server();
    let mut connecting = connect_to(server.address(), options(vec![password(PASSWORD)], HostKeyCheck::Ask));
    let Step::HostKey(_, _answer) = connecting.next().await else { panic!("the host key comes first") };
    drop(server);
    failed(result(connecting).await, SshErrorCode::Disconnected);
  });
}

/// A host that lets go of a question refuses it, and the login does not
/// wait for ever.
#[test]
fn a_dropped_answer_is_a_refusal() {
  run(async {
    let server = interactive_server();
    let mut connecting = connect_to(server.address(), options(vec![Auth::KeyboardInteractive], HostKeyCheck::Ask));
    let Step::HostKey(_, answer) = connecting.next().await else { panic!("the host key comes first") };
    answer.give(true);
    let Step::Challenge(_, answer) = connecting.next().await else { panic!("the questions come next") };
    drop(answer);
    failed(result(connecting).await, SshErrorCode::Auth);

    let mut connecting = connect_to(server.address(), options(vec![Auth::KeyboardInteractive], HostKeyCheck::Ask));
    let Step::HostKey(_, answer) = connecting.next().await else { panic!("the host key comes first") };
    drop(answer);
    failed(result(connecting).await, SshErrorCode::HostKey);
  });
}

#[test]
fn the_banner_is_kept_and_cut() {
  run(async {
    let rules = || vec![LoginRule::Password(PASSWORD.into())];
    let short = server(ServerOptions { rules: rules(), banner: Some("Hello\n".into()), ..Default::default() });
    assert_eq!(session(&short).await.info().banner.as_deref(), Some("Hello\n"));

    // The cut is inside the second one of two bytes.
    let long = "x".repeat(SSH_BANNER_MAX_BYTES - 1) + "\u{e9}\u{e9}";
    let long = server(ServerOptions { rules: rules(), banner: Some(long), ..Default::default() });
    assert_eq!(session(&long).await.info().banner, Some("x".repeat(SSH_BANNER_MAX_BYTES - 1)));
  });
}

// ---- The host key ----------------------------------------------------------------

#[test]
fn a_wrong_pin_ends_before_any_login() {
  run(async {
    let server = password_server();
    let wrong = HostKeyCheck::Pins(vec![HostKeyPin::new(ED25519, None).expect("a pin")]);
    let error = failed(
      result(connect_to(server.address(), options(vec![password(PASSWORD)], wrong))).await,
      SshErrorCode::HostKey,
    );
    assert_eq!(error.host_key.as_deref(), Some(&server.host_keys()[0]));
    let record = server.until(|record| record.connections == 1 && record.open == 0).await;
    assert!(record.logins.is_empty(), "{record:?}");
  });
}

#[test]
fn a_typed_pin_gets_the_key_of_its_type() {
  run(async {
    let server = server(ServerOptions {
      host_keys: vec![key!("ed25519_pkcs8").into(), key!("ecdsa_pkcs8").into()],
      rules: vec![LoginRule::Password(PASSWORD.into())],
      ..Default::default()
    });
    let ecdsa = server.host_keys()[1].clone();
    let log_in = |fingerprint: &str, key_type: Option<&str>| {
      let pin = HostKeyPin::new(fingerprint, key_type).expect("a pin");
      result(connect_to(server.address(), options(vec![password(PASSWORD)], HostKeyCheck::Pins(vec![pin]))))
    };
    let session = passed(log_in(&ecdsa.fingerprint, Some(&ecdsa.key_type)).await);
    assert_eq!(session.info().host_key, ecdsa);
    assert_eq!(session.info().algorithms.host_key, "ecdsa-sha2-nistp256");

    // Without the type the server presents the one this side prefers.
    let error = failed(log_in(&ecdsa.fingerprint, None).await, SshErrorCode::HostKey);
    assert_eq!(error.host_key.as_deref(), Some(&server.host_keys()[0]));

    let error = failed(log_in(RSA, Some("ssh-rsa")).await, SshErrorCode::HostKey);
    assert_eq!(error.host_key, None, "it has no key of the type");
  });
}

/// The server has the key of the pin and signs with SHA-1 only: that is a
/// matter of algorithms, which the app can allow, and no other server.
#[test]
fn a_pinned_rsa_key_that_signs_with_sha1_is_no_other_key() {
  run(async {
    let algorithms = AlgorithmChoice { host_keys: list(&["ssh-rsa"]), ..Default::default() };
    let old = server(ServerOptions {
      host_keys: vec![key!("rsa_pkcs1").into()],
      rules: vec![LoginRule::Password(PASSWORD.into())],
      algorithms: algorithms.clone(),
      ..Default::default()
    });
    let pin = typed_pin(&old.host_keys()[0]);
    let modern = options(vec![password(PASSWORD)], pin.clone());
    let error = failed(result(connect_to(old.address(), modern)).await, SshErrorCode::Algorithms);
    assert_eq!(error.server_algorithms, list(&["ssh-rsa"]));

    let mut listed = ConnectOptions::new("someone", vec![password(PASSWORD)], pin, algorithms).expect("the options");
    listed.timeout = super::TEST_MAX;
    assert_eq!(passed(result(connect_to(old.address(), listed)).await).info().algorithms.host_key, "ssh-rsa");
  });
}

#[test]
fn a_host_key_that_is_too_large_to_check_is_named() {
  run(async {
    let server = server(ServerOptions { host_keys: vec![key!("rsa_8200").into()], ..Default::default() });
    for host_key in [pins(&server), typed_pin(&server.host_keys()[0]), HostKeyCheck::Ask] {
      let connecting = connect_to(server.address(), options(vec![password(PASSWORD)], host_key));
      let error = failed(result(connecting).await, SshErrorCode::HostKey);
      assert_eq!(error.host_key, None, "it is not proven");
      assert!(error.message.contains("8200 bits") && error.message.contains("cannot be checked"), "{error}");
    }
    assert!(server.record().logins.is_empty());
  });
}

#[test]
fn the_app_decides_on_an_unknown_key() {
  run(async {
    let server = password_server();
    for accepts in [true, false] {
      let mut connecting = connect_to(server.address(), options(vec![password(PASSWORD)], HostKeyCheck::Ask));
      let Step::HostKey(key, answer) = connecting.next().await else { panic!("the login asks for the host key") };
      assert_eq!(key, server.host_keys()[0]);
      assert_eq!(server.record().logins.len(), usize::from(!accepts), "no login before the answer");
      answer.give(accepts);
      let result = result(connecting).await;
      if accepts {
        assert_eq!(passed(result).info().host_key, key);
      } else {
        assert_eq!(failed(result, SshErrorCode::HostKey).host_key.as_deref(), Some(&key));
      }
    }
    assert_eq!(server.record().logins.len(), 1);
  });
}

/// The seeds of the scripted peer's two keys.
const FIRST_KEY: [u8; 32] = [1; 32];
const OTHER_KEY: [u8; 32] = [2; 32];

fn peer_key(seed: &[u8; 32]) -> Ed25519KeyPair {
  Ed25519KeyPair::from_seed_unchecked(seed).expect("a key")
}

fn fingerprint(key: &Ed25519KeyPair) -> String {
  let mut blob = b"\0\0\0\x0bssh-ed25519\0\0\0\x20".to_vec();
  blob.extend(key.public_key().as_ref());
  let digest = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, &blob);
  format!("SHA256:{}", STANDARD_NO_PAD.encode(digest))
}

/// A session with the scripted peer.
async fn peer_session(auth: Auth) -> (Session, RekeyPeer) {
  let (near, far) = tokio::io::duplex(64 * 1024);
  let key = peer_key(&FIRST_KEY);
  let pin = HostKeyPin::new(&fingerprint(&key), Some("ssh-ed25519")).expect("a pin");
  let connecting = over(near, options(vec![auth], HostKeyCheck::Pins(vec![pin])));
  let (peer, result) = tokio::join!(RekeyPeer::accept(far, &key), result(connecting));
  (passed(result), peer)
}

fn over(stream: impl Duplex + 'static, options: ConnectOptions) -> Connecting {
  start("the peer".into(), options, async { Ok(Opened { stream: Box::new(stream), address: None }) })
}

/// The peer does not say which signatures it takes, as a server without
/// RFC 8308.
#[test]
fn an_rsa_key_signs_with_sha2_for_a_server_that_does_not_say() {
  run(async {
    let (_session, peer) = peer_session(private_key(key!("rsa_pkcs1"), None)).await;
    let algorithm = b"rsa-sha2-512";
    assert!(peer.login.windows(algorithm.len()).any(|part| part == algorithm));
  });
}

#[test]
fn a_rekey_with_the_same_key_goes_on() {
  run(async {
    let (session, mut peer) = peer_session(Auth::None).await;
    assert_eq!(session.info().remote_address, None);
    assert!(!session.info().algorithms.strict_kex, "the peer has no strict key exchange");
    assert!(peer.exchange_keys(&peer_key(&FIRST_KEY)).await);
    assert!(peer.ping().await, "the session goes on under the new keys");

    // And one that this side starts, with russh's own server.
    let server = password_server();
    let session = self::session(&server).await;
    session.russh().rekey_soon().await.expect("a rekey");
    session.russh().send_ping().await.expect("an answer after it");
  });
}

#[test]
fn a_rekey_with_another_key_ends_the_session() {
  run(async {
    let (session, mut peer) = peer_session(Auth::None).await;
    let other = peer_key(&OTHER_KEY);
    let (_, error) = tokio::join!(peer.exchange_keys(&other), session.closed());
    let error = error.expect("a reason");
    assert_eq!(error.code, SshErrorCode::HostKey, "{error}");
    assert_eq!(error.host_key.map(|key| key.fingerprint), Some(fingerprint(&other)));
    assert!(!peer.ping().await, "the connection is closed");
  });
}

// ---- Algorithms ----------------------------------------------------------------------

#[test]
fn a_server_with_older_names_only_needs_the_app_to_list_them() {
  run(async {
    let old = "diffie-hellman-group14-sha1";
    let server = server(ServerOptions {
      rules: vec![LoginRule::Password(PASSWORD.into())],
      algorithms: AlgorithmChoice { kex: list(&[old]), ..Default::default() },
      ..Default::default()
    });
    let error = failed(log_in(&server, vec![password(PASSWORD)]).await, SshErrorCode::Algorithms);
    assert_eq!(error.server_algorithms, list(&[old]));

    let mut kex = default_algorithms().kex;
    kex.push(old.into());
    let choice = AlgorithmChoice { kex: Some(kex), ..Default::default() };
    let mut options =
      ConnectOptions::new("someone", vec![password(PASSWORD)], pins(&server), choice).expect("the options");
    options.timeout = super::TEST_MAX;
    let session = passed(result(connect_to(server.address(), options)).await);
    assert_eq!(session.info().algorithms.kex, old);
    assert!(session.info().algorithms.strict_kex, "a list of the app keeps the Terrapin fix");
  });
}

// ---- Options ---------------------------------------------------------------------------

#[test]
fn an_ipv6_address_has_brackets_in_a_message() {
  assert_eq!(peer_name("::1", 22), "[::1]:22");
  assert_eq!(peer_name("127.0.0.1", 22), "127.0.0.1:22");
  assert_eq!(peer_name("example.com", 2222), "example.com:2222");
}

#[test]
fn wrong_options_are_refused_before_a_connection() {
  let refused = |auth: Vec<Auth>, host_key: HostKeyCheck, text: &str| {
    let result = ConnectOptions::new("someone", auth, host_key, AlgorithmChoice::default());
    let error = result.err().unwrap_or_default();
    assert!(error.contains(text), "{error}");
  };
  refused(vec![], HostKeyCheck::Ask, "auth is empty");
  refused(vec![Auth::None], HostKeyCheck::Pins(vec![]), "hostKey has no key");
  assert!(KeepAlive::new(Duration::ZERO, 1).is_err_and(|error| error.contains("intervalMs")));
  // russh takes 0 as "never give up".
  assert!(KeepAlive::new(KEEPALIVE, 0).is_err_and(|error| error.contains("maxMissed")));
  assert_eq!(KeepAlive::new(KEEPALIVE, 3).map(|keep_alive| keep_alive.bound()), Ok(KEEPALIVE * 4));
}

// ---- The end of a login ------------------------------------------------------------------

/// Where a login waits.
#[derive(Clone, Copy, Debug)]
enum Phase {
  Version,
  HostKey,
  Login,
  Challenge,
}

impl Phase {
  /// A login that waits in this phase, with the question it asked.
  async fn reach(self, server: &TestServer, timeout: Duration) -> (Connecting, Option<Step>) {
    let (auth, host_key) = match self {
      Phase::Version | Phase::Login => (password(PASSWORD), pins(server)),
      Phase::HostKey => (password(PASSWORD), HostKeyCheck::Ask),
      Phase::Challenge => (Auth::KeyboardInteractive, pins(server)),
    };
    let mut options = options(vec![auth], host_key);
    options.timeout = timeout;
    let mut connecting = connect_to(server.address(), options);
    let step = match self {
      // The client's version line and its lists: more than a line is.
      Phase::Version => {
        server.until(|record| record.received > 300).await;
        None
      }
      Phase::Login => {
        server.until(|record| record.logins.len() == 1).await;
        None
      }
      Phase::HostKey | Phase::Challenge => Some(connecting.next().await),
    };
    (connecting, step)
  }

  /// The same with a deadline that passes in this phase, which it returns:
  /// one that a slow machine passes before the phase is tried again, longer.
  async fn reach_before_deadline(self) -> (TestServer, Connecting, Option<Step>, Duration) {
    let mut timeout = TIMEOUT;
    loop {
      let server = self.server();
      match tokio::time::timeout(timeout, self.reach(&server, timeout)).await {
        Ok((_, Some(Step::Done(_)))) | Err(_) => timeout *= 2,
        Ok((connecting, step)) => return (server, connecting, step, timeout),
      }
    }
  }

  fn server(self) -> TestServer {
    match self {
      Phase::Version => server(ServerOptions { fault: Some(Fault::SilentAfterVersion), ..Default::default() }),
      Phase::Login => server(ServerOptions { fault: Some(Fault::SilentAtLogin), ..Default::default() }),
      Phase::HostKey => password_server(),
      Phase::Challenge => interactive_server(),
    }
  }
}

/// `signal`: the host drops the login, and the server sees the socket close
/// whatever the login waited for.
#[test]
fn a_dropped_login_closes_the_socket_in_every_phase() {
  run(async {
    for phase in [Phase::Version, Phase::HostKey, Phase::Login, Phase::Challenge] {
      let server = phase.server();
      let (connecting, step) = phase.reach(&server, super::TEST_MAX).await;
      assert_eq!(server.record().open, 1, "{phase:?}");
      drop(connecting);
      server.until(|record| record.open == 0).await;
      // Nothing waits for an answer any more, russh's loop included.
      match step {
        Some(Step::HostKey(_, mut answer)) => answer.unwanted().await,
        Some(Step::Challenge(_, mut answer)) => answer.unwanted().await,
        _ => {}
      }
    }
  });
}

/// The same after the login passed, with a session nobody took.
#[test]
fn a_login_dropped_at_its_end_closes_the_session() {
  run(async {
    let server = password_server();
    let connecting = connect_to(server.address(), options(vec![password(PASSWORD)], pins(&server)));
    server.until(|record| record.sessions == 1).await;
    drop(connecting);
    server.until(|record| record.open == 0).await;
  });
}

#[test]
fn the_deadline_ends_the_login_in_every_phase() {
  run(async {
    let version = async {
      let (server, connecting, ..) = Phase::Version.reach_before_deadline().await;
      failed(result(connecting).await, SshErrorCode::Timeout);
      server.until(|record| record.open == 0).await;
    };
    let login = async {
      let (server, connecting, ..) = Phase::Login.reach_before_deadline().await;
      let error = failed(result(connecting).await, SshErrorCode::Timeout);
      assert!(error.message.starts_with("SSH login to 127.0.0.1:"), "{error}");
      server.until(|record| record.open == 0).await;
    };
    // A name lookup or a TCP connect that does not end.
    let open = async {
      let mut options = options(vec![Auth::None], HostKeyCheck::Ask);
      options.timeout = TIMEOUT;
      failed(result(start("the peer".into(), options, std::future::pending())).await, SshErrorCode::Timeout);
    };
    tokio::join!(version, login, open);
  });
}

/// The time the app's own function takes is not the server's.
#[test]
fn the_deadline_waits_for_the_app() {
  run_paused(async {
    let started = tokio::time::Instant::now();
    let asking = watch::Sender::new(false);
    let app = async {
      for _ in 0..2 {
        tokio::time::sleep(Duration::from_secs(3)).await;
        asking.send_replace(true);
        tokio::time::sleep(Duration::from_secs(1000)).await;
        asking.send_replace(false);
      }
    };
    tokio::join!(deadline(Duration::from_secs(10), asking.clone()), app);
    assert_eq!(started.elapsed().as_secs(), 2010);
  });
  run(async {
    let (_server, connecting, step, timeout) = Phase::HostKey.reach_before_deadline().await;
    let Some(Step::HostKey(_, answer)) = step else { panic!("the login asks for the host key") };
    // Not a wait for something: this is the app's own time.
    tokio::time::sleep(timeout + timeout / 10).await;
    answer.give(false);
    failed(result(connecting).await, SshErrorCode::HostKey);
  });
}

// ---- The end of a session ------------------------------------------------------------------

#[test]
fn close_settles_closed_and_the_server_sees_it() {
  run(async {
    let server = password_server();
    let session = session(&server).await;
    let closed = session.closed();
    session.close();
    assert_eq!(closed.await, None);
    assert_eq!(session.closed().await, None, "also when it is asked after the end");
    server.until(|record| record.open == 0).await;
    session.close();
  });
}

/// russh's loop hangs in a write that nobody takes, so it never sees the
/// close. The socket closes after the grace all the same.
#[test]
fn close_ends_a_session_whose_write_is_stuck() {
  run(async {
    let server = write_server();
    let (session, relay) = relayed(&server, None).await;
    let relay = stuck_write(&session, relay).await;
    session.close();
    assert_eq!(session.closed().await, None);
    relay.near_closes().await;
  });
}

#[test]
fn a_dropped_session_closes() {
  run(async {
    let server = password_server();
    let session = session(&server).await;
    let closed = session.closed();
    drop(session);
    assert_eq!(closed.await, None);
    server.until(|record| record.open == 0).await;
  });
}

#[test]
fn a_server_that_ends_the_session_is_quoted() {
  run(async {
    let server = password_server();
    let session = session(&server).await;
    server.disconnect("Going down\r\nfor maintenance");
    let error = session.closed().await.expect("a reason");
    assert_eq!(error.code, SshErrorCode::Disconnected);
    assert!(error.message.ends_with("Going down  for maintenance"), "{error}");
    server.until(|record| record.open == 0).await;
  });
}

/// Every kind of channel a server can open is refused, and the session goes
/// on.
#[test]
fn a_channel_the_server_opens_is_refused() {
  run(async {
    let server = password_server();
    let session = session(&server).await;
    for kind in [
      ServerChannel::Session,
      ServerChannel::Agent,
      ServerChannel::X11,
      ServerChannel::DirectTcp,
      ServerChannel::DirectSocket,
      ServerChannel::ForwardedTcp,
      ServerChannel::ForwardedSocket,
    ] {
      assert_eq!(server.open_channel(kind).await, Ok(false), "{kind:?}");
    }
    session.russh().send_ping().await.expect("the session goes on");
  });
}

/// A server that sends to a session that closes does not lose the goodbye,
/// and one that never closes its side gets the whole grace and no more.
#[test]
fn a_session_that_closes_lingers_for_the_grace() {
  run(async {
    let (near, far) = tokio::io::duplex(LINK_BYTES);
    let (near, near_closed) = held(near);
    let connecting = over(near, options(vec![Auth::None], HostKeyCheck::Ask));
    let key = peer_key(&FIRST_KEY);
    let accepts = async {
      let mut connecting = connecting;
      let Step::HostKey(_, answer) = connecting.next().await else { panic!("the host key comes first") };
      answer.give(true);
      passed(result(connecting).await)
    };
    let (mut peer, session) = tokio::join!(RekeyPeer::accept(far, &key), accepts);
    let started = Instant::now();
    session.close();
    assert_eq!(session.closed().await, None);
    peer.goodbye().await;
    // The peer holds its side open.
    near_closed.await.expect_err("nothing is sent");
    assert!(started.elapsed() >= Duration::from_millis(SSH_CLOSE_GRACE_MS), "{:?}", started.elapsed());
    drop(peer);
  });
}

/// Stands between a client and a `TestServer`, and can stop to forward
/// without a sign to either side: a link that drops without a FIN.
pub(super) struct Relay {
  stuck: watch::Sender<bool>,
  /// Its result holds both ends open.
  forward: JoinHandle<(DuplexStream, TcpStream)>,
  /// Fails once the client dropped its stream.
  near: oneshot::Receiver<()>,
}

/// What the link holds, far less than `STUCK_WRITE_BYTES`.
const LINK_BYTES: usize = 64 * 1024;
const STUCK_WRITE_BYTES: usize = 4 * 1024 * 1024;

impl Relay {
  /// The link drops.
  pub(super) fn drop_link(&self) {
    self.stuck.send_replace(true);
  }

  /// Waits until the client closed its side of the dropped link. It reads
  /// nothing: that would set a write that waits free.
  pub(super) async fn near_closes(self) {
    self.near.await.expect_err("nothing is sent");
    drop(self.forward);
  }
}

/// `stream`, and what fails once it is dropped.
fn held(stream: DuplexStream) -> (impl Duplex + 'static, oneshot::Receiver<()>) {
  let (held, dropped) = oneshot::channel::<()>();
  // The inspector is there for what it holds.
  let stream = InspectReader::new(stream, move |_: &[u8]| {
    let _ = &held;
  });
  (stream, dropped)
}

/// A session with `server` through a relay.
pub(super) async fn relayed(server: &TestServer, keep_alive: Option<KeepAlive>) -> (Session, Relay) {
  let mut options = options(vec![password(PASSWORD)], pins(server));
  options.keep_alive = keep_alive;
  relayed_with(server, options).await
}

pub(super) async fn relayed_with(server: &TestServer, options: ConnectOptions) -> (Session, Relay) {
  let mut socket = TcpStream::connect(server.address()).await.expect("a connection to the server");
  let (near, mut far) = tokio::io::duplex(LINK_BYTES);
  let stuck = watch::Sender::new(false);
  let mut drops = stuck.subscribe();
  let forward = tokio::spawn(async move {
    tokio::select! {
      _ = tokio::io::copy_bidirectional(&mut far, &mut socket) => {}
      _ = drops.wait_for(|stuck| *stuck) => {}
    }
    (far, socket)
  });
  let (near, near_closed) = held(near);
  (passed(result(over(near, options)).await), Relay { stuck, forward, near: near_closed })
}

/// A server whose window takes `STUCK_WRITE_BYTES` at once, so a write waits
/// for the link and not for the window.
fn write_server() -> TestServer {
  server(ServerOptions {
    rules: vec![LoginRule::Password(PASSWORD.into())],
    window: 2 * STUCK_WRITE_BYTES as u32,
    ..Default::default()
  })
}

/// What a machine under load may add to a time.
pub(super) const SLACK: Duration = Duration::from_secs(20);

/// Drops the link of `session` during a write.
async fn stuck_write(session: &Session, relay: Relay) -> Relay {
  let channel = session.russh().channel_open_session().await.expect("a channel");
  relay.drop_link();
  tokio::spawn(async move { channel.data(&bytes(STUCK_WRITE_BYTES, 1)[..]).await });
  relay
}

#[test]
fn a_link_that_drops_ends_an_idle_session() {
  run(async {
    let server = password_server();
    let keep_alive = KeepAlive::new(Duration::from_millis(100), 2).expect("a keepalive");
    let (session, relay) = relayed(&server, Some(keep_alive)).await;
    relay.drop_link();
    let error = session.closed().await.expect("a reason");
    assert_eq!(error.code, SshErrorCode::Disconnected);
    assert!(error.message.ends_with("the server does not answer"), "{error}");
    relay.near_closes().await;
  });
}

/// The answers of the server count, so a session without any other traffic
/// stays.
#[test]
fn an_idle_session_goes_on() {
  run(async {
    let server = password_server();
    let keep_alive = KeepAlive::new(Duration::from_millis(400), 4).expect("a keepalive");
    let mut options = options(vec![password(PASSWORD)], pins(&server));
    options.keep_alive = Some(keep_alive);
    let session = passed(result(connect_to(server.address(), options)).await);
    let ended = tokio::time::timeout(3 * keep_alive.bound(), session.closed()).await;
    assert!(ended.is_err(), "{ended:?}");
    session.russh().send_ping().await.expect("the session goes on");
  });
}

/// russh's keepalive does not run during a write.
#[test]
fn a_link_that_drops_ends_a_session_in_a_write() {
  run(async {
    let server = write_server();
    // Long enough that the write waits before the keepalive gives up.
    let keep_alive = KeepAlive::new(Duration::from_millis(1500), 1).expect("a keepalive");
    let (session, relay) = relayed(&server, Some(keep_alive)).await;
    let relay = stuck_write(&session, relay).await;
    let started = Instant::now();
    let error = session.closed().await.expect("a reason");
    let took = started.elapsed();
    assert!(took < keep_alive.bound() + SLACK, "{took:?}");
    assert_eq!(error.code, SshErrorCode::Disconnected);
    assert!(error.message.ends_with("the server takes no more data"), "{error}");
    relay.near_closes().await;
  });
}

// ---- What the host's thread holds ------------------------------------------------------------

#[test]
fn the_hosts_handles_can_move_between_threads() {
  fn moves<T: Send + 'static>() {}
  moves::<Connecting>();
  moves::<Session>();
  moves::<Step>();
  moves::<Command>();
  moves::<Child>();
  moves::<ByteStream>();
  moves::<ChannelStream>();
  moves::<Carrier>();
}

// ---- Secrets -----------------------------------------------------------------------------------

/// Looks for secrets in every log line of the process.
struct Watch {
  /// What no line may hold; empty while no test looks.
  secrets: Mutex<Vec<String>>,
  found: Mutex<Vec<String>>,
  lines: AtomicUsize,
}

static WATCH: Watch =
  Watch { secrets: Mutex::new(Vec::new()), found: Mutex::new(Vec::new()), lines: AtomicUsize::new(0) };

impl log::Log for Watch {
  fn enabled(&self, _: &log::Metadata<'_>) -> bool {
    true
  }

  fn log(&self, record: &log::Record<'_>) {
    let line = format!("{}: {}", record.target(), record.args());
    self.lines.fetch_add(usize::from(record.target().starts_with("russh")), Ordering::Relaxed);
    let secrets = self.secrets.lock().unwrap_or_else(PoisonError::into_inner);
    if secrets.iter().any(|secret| line.contains(secret.as_str())) {
      self.found.lock().unwrap_or_else(PoisonError::into_inner).push(line);
    }
  }

  fn flush(&self) {}
}

/// The ways a log line could show `secret`: as text, as a list of bytes, in
/// hexadecimal digits.
fn shapes(secret: &[u8]) -> Vec<String> {
  let bytes = format!("{secret:?}");
  let hex: String = secret.iter().map(|byte| format!("{byte:02x}")).collect();
  let mut shapes = vec![bytes[1..bytes.len() - 1].to_string(), hex.to_uppercase(), hex];
  shapes.extend(String::from_utf8(secret.to_vec()));
  shapes
}

/// Every way a login can end, and commands with a secret in the line, a
/// variable and stdin, with every line of the log at the finest level
/// and every error.
#[test]
fn no_error_and_no_log_line_holds_a_secret() {
  const SECRET: &str = "hunter2-in-a-test";
  const WRONG_SECRET: &str = "hunter3-in-a-test";
  let key = generate_key(KeyType::Ed25519, "").expect("a key");
  let mut secrets: Vec<String> = [SECRET, WRONG_SECRET].iter().flat_map(|secret| shapes(secret.as_bytes())).collect();
  secrets.extend(key.private_key.lines().filter(|line| !line.starts_with("-----")).skip(1).map(str::to_string));
  let private = decode_secret_key(&key.private_key, None).expect("the key reads");
  let seed = private.key_data().ed25519().expect("an Ed25519 key").private.to_bytes();
  secrets.extend(shapes(&seed));

  *WATCH.secrets.lock().unwrap_or_else(PoisonError::into_inner) = secrets.clone();
  log::set_logger(&WATCH).expect("no other test sets a logger");
  log::set_max_level(log::LevelFilter::Trace);

  let errors = run(async {
    let server = server(ServerOptions {
      rules: vec![
        LoginRule::Password(SECRET.into()),
        LoginRule::Key(key.info.fingerprint.clone()),
        LoginRule::Interactive(vec![Round {
          prompts: vec![("Code: ".into(), false)],
          answers: vec![SECRET.into()],
          ..Default::default()
        }]),
      ],
      env: vec!["TOKEN".into()],
      ..Default::default()
    });
    let mut errors = vec![failed(log_in(&server, vec![password(WRONG_SECRET)]).await, SshErrorCode::Auth)];
    let session = passed(log_in(&server, vec![password(SECRET)]).await);
    let shell = ShellOptions::new(vec![("TOKEN".into(), SECRET.into())], None, UnreadLimits::default());
    let shell = shell.expect("the options");
    // A line that runs and one that the server ends; `env` prints the value.
    for line in [format!("env TOKEN; cat; say {WRONG_SECRET}"), format!("die; say {WRONG_SECRET}")] {
      let command = CommandOptions { shell: shell.clone(), stdin: Some(SECRET.into()), ..Default::default() };
      let _ = session.command(&line, command).expect("a command").output().await;
    }
    let refuses = self::server(ServerOptions { rules: vec![LoginRule::Password(SECRET.into())], ..Default::default() });
    let session = passed(log_in(&refuses, vec![password(SECRET)]).await);
    for shell in [shell, ShellOptions::default()] {
      let refused = CommandOptions { shell, max_output: 1, ..Default::default() };
      match session.command(&format!("say {SECRET}"), refused).expect("a command").output().await {
        Err(OutputError::Ssh(error)) => errors.push(error),
        Err(error @ OutputError::TooLarge { .. }) => assert!(!error.to_string().contains(SECRET), "{error}"),
        Ok(done) => panic!("{done:?}"),
      }
    }
    let closes = self::server(ServerOptions {
      rules: vec![LoginRule::Password(SECRET.into())],
      fault: Some(Fault::ClosesAtCommand),
      ..Default::default()
    });
    let session = passed(log_in(&closes, vec![password(SECRET)]).await);
    let command = session.command(&format!("say {SECRET}"), CommandOptions::default()).expect("a command");
    errors.push(command.spawn().await.err().expect("no program"));
    passed(log_in(&server, vec![private_key(&key.private_key, Some(SECRET))]).await);
    let encrypted = vec![private_key(key!("ed25519_enc"), Some(WRONG_SECRET))];
    errors.push(failed(log_in(&server, encrypted).await, SshErrorCode::Key));
    let broken = key.private_key.replace("OPENSSH", "OTHER");
    errors.push(failed(log_in(&server, vec![private_key(&broken, None)]).await, SshErrorCode::Key));
    passed(answer(&server, &[SECRET]).await.1);
    errors.push(failed(answer(&server, &[WRONG_SECRET]).await.1, SshErrorCode::Auth));
    errors.push(failed(answer(&server, &[SECRET, WRONG_SECRET]).await.1, SshErrorCode::Auth));
    let hangs_up = self::server(ServerOptions { fault: Some(Fault::HangUpAtLogin), ..Default::default() });
    errors.push(failed(log_in(&hangs_up, vec![password(SECRET)]).await, SshErrorCode::Disconnected));
    errors
  });
  log::set_max_level(log::LevelFilter::Off);
  WATCH.secrets.lock().unwrap_or_else(PoisonError::into_inner).clear();

  for error in errors {
    let text = format!("{error} {error:?}");
    assert!(!secrets.iter().any(|secret| text.contains(secret.as_str())), "{text}");
  }
  assert!(WATCH.lines.load(Ordering::Relaxed) > 0, "russh logs, and the test sees it");
  let found = WATCH.found.lock().unwrap_or_else(PoisonError::into_inner);
  assert!(found.is_empty(), "{found:?}");
}
