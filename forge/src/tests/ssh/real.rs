//! Sessions with real servers: OpenSSH with PAM, and Dropbear.
//!
//! `.github/scripts/ssh-test-servers.sh` starts them and says where they are
//! in the environment. The tests are ignored without it, and fail when a
//! server is not there:
//!
//! `cargo test -p forge --lib --features ssh -- --ignored ssh::real --test-threads=1`
//!
//! One test at a time: a server takes only so many logins at once
//! (`MaxStartups` of OpenSSH), and refuses the others.

use std::future::Future;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use super::channel::{
  all, assert_same, code, line, many, next, output, shell, signal, spawn, spawn_with, FOREVER, MIB,
};
use super::session::{connect_to, failed, methods, passed, password, private_key, result};
use super::{run, TEST_MAX};
use crate::ssh::channel::state::KILL_AGAIN_DIVISOR;
use crate::ssh::{
  connect_over, generate_key, AlgorithmChoice, Auth, AuthMethod, Carrier, Challenge, Child, CommandOptions,
  ConnectOptions, Exit, HostKeyCheck, HostKeyPin, KeyType, OutputError, Pty, Session, ShellOptions, SshError,
  SshErrorCode, Step, UnreadLimits, SSH_WINDOW_BYTES,
};

/// What goes through a program and back.
const TRANSFER_BYTES: usize = 16 * MIB;

/// More stderr than waits unread at the app and on the way to it.
const LATE_STDERR_BYTES: usize = 3 * MIB;

/// How long a server may take to end a program that got its signal, and the
/// pause between two looks.
const GONE_WITHIN: Duration = Duration::from_secs(10);
const LOOK_AGAIN: Duration = Duration::from_millis(20);

/// The `timeout` of a command that takes longer.
const COMMAND_TIMEOUT: Duration = Duration::from_millis(300);

/// Programs that are killed before they show that they run. OpenSSH loses the
/// first signal of some of them, on a busy machine more than on another.
const KILLED_AT_START: usize = 50;

/// `MaxSessions` of OpenSSH, whose default the servers keep.
const OPENSSH_MAX_SESSIONS: usize = 10;

fn setting(name: &str) -> String {
  std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set: .github/scripts/ssh-test-servers.sh sets it"))
}

struct Server {
  address: SocketAddr,
  host_key: String,
}

impl Server {
  fn named(name: &str) -> Server {
    // Shown when the test fails.
    println!("server: {name}");
    let address = setting(name).parse().expect("an address with its port");
    Server { address, host_key: setting(&format!("{name}_HOST_KEY")) }
  }

  fn openssh() -> Server {
    Server::named("SSH_TEST_OPENSSH")
  }

  fn dropbear() -> Server {
    Server::named("SSH_TEST_DROPBEAR")
  }

  fn options(&self, auth: Auth) -> ConnectOptions {
    let pin = HostKeyPin::new(&self.host_key, Some("ssh-ed25519")).expect("a pin");
    let pins = HostKeyCheck::Pins(vec![pin]);
    ConnectOptions::new(&setting("SSH_TEST_USER"), vec![auth], pins, AlgorithmChoice::default()).expect("the options")
  }

  async fn log_in(&self, auth: Auth) -> Result<Session, SshError> {
    result(connect_to(self.address, self.options(auth))).await
  }

  /// A login with the key that ssh-keygen made.
  async fn session(&self) -> Session {
    passed(self.log_in(user_key()).await)
  }
}

fn user_key() -> Auth {
  let text = std::fs::read_to_string(setting("SSH_TEST_KEY")).expect("the user's key");
  private_key(&text, None)
}

fn on_each<T: Future<Output = ()>>(test: impl Fn(Server) -> T) {
  run(test(Server::openssh()));
  run(test(Server::dropbear()));
}

async fn answers(session: &Session) {
  let done = output(session, "echo here", CommandOptions::default()).await.expect("another command runs");
  assert_eq!(done.stdout, b"here\n");
}

/// How many programs of the test user have `mark` in their command line. The
/// brackets keep the search from finding itself.
async fn running(session: &Session, mark: &str) -> usize {
  let (first, rest) = mark.split_at(1);
  let search = format!("pgrep -c -u $(id -u) -f '[{first}]{rest}'");
  let done = output(session, &search, CommandOptions::default()).await.expect("the search runs");
  String::from_utf8(done.stdout).expect("text").trim().parse().expect("a count")
}

/// Ends the programs with `mark`.
async fn end(session: &Session, mark: &str) {
  let (first, rest) = mark.split_at(1);
  let line = format!("pkill -u $(id -u) -f '[{first}]{rest}'");
  assert_eq!(output(session, &line, CommandOptions::default()).await.expect("it runs").exit, code(0));
  assert_gone(session, mark).await;
}

/// Waits until no program with `mark` is left.
async fn assert_gone(session: &Session, mark: &str) {
  let started = Instant::now();
  while running(session, mark).await > 0 {
    assert!(started.elapsed() < GONE_WITHIN, "{mark} runs on");
    tokio::time::sleep(LOOK_AGAIN).await;
  }
}

async fn assert_echoes(session: &Session) {
  let data = many(TRANSFER_BYTES);
  let options = CommandOptions { stdin: Some(data.clone()), ..Default::default() };
  let done = output(session, "cat; exit 7", options).await.expect("cat runs");
  assert_same(&done.stdout, &data);
  assert_eq!(done.exit, code(7));
}

// ---- Programs ----------------------------------------------------------------------

#[test]
#[ignore = "needs the servers of ssh-test-servers.sh"]
fn data_goes_through_a_real_program_beside_one_that_nobody_reads() {
  on_each(|server| async move {
    let session = server.session().await;
    let held = spawn(&session, "cat /dev/zero").await;
    assert_echoes(&session).await;
    held.kill();
    assert_eq!(held.status().await, Ok(Exit::default()));
    answers(&session).await;
  });
}

#[test]
#[ignore = "needs the servers of ssh-test-servers.sh"]
fn a_real_program_says_how_it_ended() {
  on_each(|server| async move {
    let session = server.session().await;
    let run = |line| output(&session, line, CommandOptions::default());
    assert_eq!(run("exit 127").await.expect("it runs").exit, code(127));
    let done = run("echo out; echo err 1>&2; exit 3").await.expect("it runs");
    assert_eq!((done.stdout, done.stderr, done.exit), (b"out\n".to_vec(), b"err\n".to_vec(), code(3)));
    let done = run("no-such-program").await.expect("the shell runs");
    assert_eq!(done.exit, code(127));
    assert!(!done.stderr.is_empty(), "the shell says why");
  });
}

#[test]
#[ignore = "needs the servers of ssh-test-servers.sh"]
fn a_signal_reaches_a_real_program() {
  on_each(|server| async move {
    let session = server.session().await;
    let child = spawn(&session, "echo ready; exec sleep 600").await;
    assert_eq!(line(&mut child.stdout()).await, "ready");
    child.signal("SIGTERM").expect("a signal");
    assert_eq!(child.status().await, Ok(signal("SIGTERM")));

    let child = spawn(&session, "trap 'exit 5' USR2; echo ready; while :; do sleep 0.1; done").await;
    assert_eq!(line(&mut child.stdout()).await, "ready");
    child.signal("SIGUSR2").expect("a signal");
    assert_eq!(child.status().await, Ok(code(5)));
    answers(&session).await;
  });
}

#[test]
#[ignore = "needs the servers of ssh-test-servers.sh"]
fn stderr_that_is_read_late_is_whole() {
  on_each(|server| async move {
    let mut options = server.options(user_key());
    // The test reads when it wants, however slow the machine is.
    options.stderr_wait = FOREVER;
    let session = passed(result(connect_to(server.address, options)).await);
    let child = spawn(&session, &format!("head -c {LATE_STDERR_BYTES} /dev/zero 1>&2; echo out")).await;
    let (mut stdout, stderr) = (child.stdout(), child.stderr());
    let (out, err) = tokio::join!(line(&mut stdout), all(stderr));
    assert_eq!((out.as_str(), err.len()), ("out", LATE_STDERR_BYTES));
    assert_eq!(child.status().await, Ok(code(0)));
  });
}

#[test]
#[ignore = "needs the servers of ssh-test-servers.sh"]
fn a_real_terminal_has_its_size_and_the_new_one() {
  on_each(|server| async move {
    let session = server.session().await;
    let pty = Pty::new(80, 24, None).expect("a terminal");
    let options = CommandOptions { shell: shell(&[], Some(pty)), ..Default::default() };
    let script = "trap 'stty size; exit 0' WINCH; echo $(stty size) $TERM; while :; do sleep 0.1; done";
    let child = spawn_with(&session, script, options).await.expect("it runs");
    let mut stdout = child.stdout();
    assert_eq!(line(&mut stdout).await, "24 80 xterm-256color");
    child.resize(100, 30).expect("a new size");
    assert_eq!(line(&mut stdout).await, "30 100");
    assert_eq!(child.status().await, Ok(code(0)));
  });
}

#[test]
#[ignore = "needs the servers of ssh-test-servers.sh"]
fn a_real_shell_runs_what_is_typed() {
  on_each(|server| async move {
    let session = server.session().await;
    let child = session.shell(ShellOptions::default()).await.expect("a shell");
    child.write(b"echo typed; exit 4\n".to_vec()).await.expect("stdin is open");
    let out = String::from_utf8(all(child.stdout()).await).expect("text");
    assert!(out.ends_with("typed\n"), "{out}");
    assert_eq!(child.status().await, Ok(code(4)));
  });
}

#[test]
#[ignore = "needs the servers of ssh-test-servers.sh"]
fn a_real_subsystem_answers() {
  /// SFTP's first message, version 3, and the type of its answer
  /// (draft-ietf-secsh-filexfer-02, 4).
  const SFTP_INIT: [u8; 9] = [0, 0, 0, 5, 1, 0, 0, 0, 3];
  const SFTP_VERSION: u8 = 2;
  on_each(|server| async move {
    let session = server.session().await;
    let subsystem = |name| session.subsystem(name, UnreadLimits::default()).expect("a name");
    let child = subsystem("sftp").await.expect("sftp runs");
    child.write(SFTP_INIT.to_vec()).await.expect("stdin is open");
    let answer = next(&mut child.stdout()).await.expect("an answer").expect("an answer");
    assert_eq!(answer.get(SFTP_INIT.len() - 5), Some(&SFTP_VERSION));
    child.close_stdin().await.expect("stdin ends");
    assert_eq!(child.status().await, Ok(code(0)));
    let error = subsystem("no-such-subsystem").await.err().expect("a refusal");
    assert_eq!(error.code, SshErrorCode::Refused);
    answers(&session).await;
  });
}

#[test]
#[ignore = "needs the servers of ssh-test-servers.sh"]
fn a_variable_that_a_real_server_refuses_fails_the_command() {
  on_each(|server| async move {
    let session = server.session().await;
    let options = CommandOptions { shell: shell(&[("TOKEN", "x")], None), ..Default::default() };
    let error = spawn_with(&session, "echo never", options).await.err().expect("a refusal");
    assert_eq!(error.code, SshErrorCode::Refused);
    assert!(error.message.contains("TOKEN"), "{error}");
    answers(&session).await;
  });
  run(async {
    let session = Server::openssh().session().await;
    let options = CommandOptions { shell: shell(&[("SSH_TEST_VARIABLE", "a value")], None), ..Default::default() };
    assert_eq!(output(&session, "echo $SSH_TEST_VARIABLE", options).await.expect("it runs").stdout, b"a value\n");
  });
}

#[test]
#[ignore = "needs the servers of ssh-test-servers.sh"]
fn a_program_past_the_limit_of_openssh_is_refused() {
  run(async {
    let session = Server::openssh().session().await;
    let mut children = Vec::new();
    for _ in 0..OPENSSH_MAX_SESSIONS {
      children.push(spawn(&session, "cat").await);
    }
    let error = spawn_with(&session, "cat", CommandOptions::default()).await.err().expect("a refusal");
    assert_eq!(error.code, SshErrorCode::Refused);
    let child = children.pop().expect("the last one");
    child.close_stdin().await.expect("stdin ends");
    assert_eq!(child.status().await, Ok(code(0)));
    // OpenSSH says how a program ended before it gives its place free.
    let next = loop {
      match spawn_with(&session, "exit 3", CommandOptions::default()).await {
        Ok(child) => break child,
        Err(error) => assert_eq!(error.code, SshErrorCode::Refused),
      }
    };
    assert_eq!(next.status().await, Ok(code(3)));
  });
}

/// `kill` alone, after a signal, right after the start, and by a timeout and
/// a bound. Each program is one process: Dropbear signals only the first one
/// of a command line.
#[test]
#[ignore = "needs the servers of ssh-test-servers.sh"]
fn a_killed_program_is_gone_from_a_real_server() {
  on_each(|server| async move {
    let session = server.session().await;
    let child = spawn(&session, "echo ready; exec sleep 3001").await;
    assert_eq!(line(&mut child.stdout()).await, "ready");
    assert_eq!(running(&session, "sleep 3001").await, 1);
    child.kill();
    assert_eq!(child.status().await, Ok(Exit::default()));
    assert_gone(&session, "sleep 3001").await;

    let child = spawn(&session, "trap '' TERM; echo ready; exec sleep 3002").await;
    assert_eq!(line(&mut child.stdout()).await, "ready");
    child.signal("SIGTERM").expect("a signal");
    child.kill();
    assert_gone(&session, "sleep 3002").await;

    for _ in 0..KILLED_AT_START {
      spawn(&session, "exec sleep 3003").await.kill();
    }
    assert_gone(&session, "sleep 3003").await;

    let options = CommandOptions { timeout: Some(COMMAND_TIMEOUT), ..Default::default() };
    let error = output(&session, "exec sleep 3004", options.clone()).await.expect_err("it takes too long");
    assert!(matches!(error, OutputError::Ssh(error) if error.code == SshErrorCode::Timeout));
    let child = spawn_with(&session, "exec sleep 3004", options).await.expect("it runs");
    assert_eq!(child.status().await, Ok(Exit::default()));
    assert_gone(&session, "sleep 3004").await;

    let options = CommandOptions { max_output: 1, ..Default::default() };
    let error = output(&session, "echo ready; exec sleep 3005", options).await.expect_err("it is too large");
    assert!(matches!(error, OutputError::TooLarge { .. }));
    assert_gone(&session, "sleep 3005").await;
  });
}

#[test]
#[ignore = "needs the servers of ssh-test-servers.sh"]
fn killed_programs_leave_room_for_the_next_one() {
  on_each(|server| async move {
    let session = server.session().await;
    for _ in 0..OPENSSH_MAX_SESSIONS {
      spawn(&session, "sleep 3008").await.kill();
    }
    // At once, without a refusal.
    answers(&session).await;
    assert_eq!(running(&session, "sleep 3008").await, 0);
  });
}

/// The next program can start before OpenSSH has room for it, when the session
/// does not wait. What OpenSSH refuses did not run. Not so at Dropbear 2022.83:
/// it can close the channel of a program that runs.
#[test]
#[ignore = "needs the servers of ssh-test-servers.sh"]
fn openssh_does_not_run_what_it_refuses_beside_killed_programs() {
  const ROUNDS: usize = 20;
  run(async {
    let server = Server::openssh();
    let mut options = server.options(user_key());
    options.wait_for_killed = Duration::ZERO;
    let session = passed(result(connect_to(server.address, options)).await);
    let other = server.session().await;
    let file = output(&other, "mktemp", CommandOptions::default()).await.expect("a file").stdout;
    let file = String::from_utf8(file).expect("text").trim().to_string();
    let mut ran = 0;
    for _ in 0..ROUNDS {
      let mut children = Vec::new();
      while children.len() < OPENSSH_MAX_SESSIONS {
        match session.command("exec sleep 3010", CommandOptions::default()).expect("a command").spawn().await {
          Ok(child) => children.push(child),
          Err(error) => assert_eq!(error.code, SshErrorCode::Refused, "{error}"),
        }
      }
      children.iter().for_each(Child::kill);
      match output(&session, &format!("echo ran >> {file}"), CommandOptions::default()).await {
        Ok(_) => ran += 1,
        Err(OutputError::Ssh(error)) => assert_eq!(error.code, SshErrorCode::Refused, "{error}"),
        Err(error) => panic!("{error}"),
      }
    }
    assert!(ran < ROUNDS, "no program was refused");
    let count =
      output(&other, &format!("wc -l < {file}; rm {file}"), CommandOptions::default()).await.expect("a count");
    assert_eq!(String::from_utf8(count.stdout).expect("text").trim(), ran.to_string());
    assert_gone(&other, "sleep 3010").await;
  });
}

/// What a program starts in a session of its own gets no signal, and holds
/// the output of the killed one open. The server reports the end all the
/// same, and has room for the next program at once.
#[test]
#[ignore = "needs the servers of ssh-test-servers.sh"]
fn a_program_that_gets_away_from_a_kill_holds_nobody_up() {
  // Far longer than a server takes to report the end, on a busy machine too.
  const WAIT: Duration = Duration::from_secs(30);
  on_each(|server| async move {
    let mut options = server.options(user_key());
    (options.wait_for_killed, options.killed_linger) = (WAIT, WAIT);
    let session = passed(result(connect_to(server.address, options)).await);
    for left in 1..=OPENSSH_MAX_SESSIONS + 1 {
      let child = spawn(&session, "setsid sh -c 'echo ready; exec sleep 3009' & wait").await;
      assert_eq!(line(&mut child.stdout()).await, "ready");
      let started = Instant::now();
      child.kill();
      assert_eq!(running(&session, "sleep 3009").await, left);
      assert!(started.elapsed() < WAIT / KILL_AGAIN_DIVISOR, "{:?}", started.elapsed());
    }
    end(&session, "sleep 3009").await;
  });
}

/// The line of a launcher that cleans up when its program ends, as one that
/// stops a service and starts it again: at its end it writes `mark` to `file`.
/// `after` runs when its program read the end of stdin.
fn launcher(mark: &str, file: &str, after: &str) -> String {
  format!(
    "exec sh -c 'trap \"\" PIPE; trap \"echo {mark} >> {file}\" EXIT; echo ready; cat > /dev/null; {after}: {mark}'"
  )
}

async fn temporary_file(session: &Session) -> String {
  let file = output(session, "mktemp", CommandOptions::default()).await.expect("a file").stdout;
  String::from_utf8(file).expect("text").trim().to_string()
}

/// What `file` holds, which is gone then.
async fn take(session: &Session, file: &str) -> String {
  let line = format!("cat {file}; rm {file}");
  let text = output(session, &line, CommandOptions::default()).await.expect("the file").stdout;
  String::from_utf8(text).expect("text")
}

/// The end of its stdin is what a launcher hears of `close`. SIGKILL gives a
/// shell no time for its `trap`.
#[test]
#[ignore = "needs the servers of ssh-test-servers.sh"]
fn a_launcher_cleans_up_after_a_close_and_not_after_a_kill() {
  on_each(|server| async move {
    let session = server.session().await;
    let file = temporary_file(&session).await;
    for mark in ["launcher-3011", "launcher-3012", "launcher-3013"] {
      let its_session = server.session().await;
      let child = spawn(&its_session, &launcher(mark, &file, "")).await;
      assert_eq!(line(&mut child.stdout()).await, "ready");
      child.write(b"some input".to_vec()).await.expect("it reads");
      match mark {
        "launcher-3011" => child.close(),
        "launcher-3012" => child.kill(),
        _ => its_session.close(),
      }
      assert_gone(&session, mark).await;
    }
    assert_eq!(take(&session, &file).await, "launcher-3011\nlauncher-3013\n");
  });
}

/// The way for a program that writes more after the end of its stdin than a
/// window: at Dropbear such a program stops after a `close`.
#[test]
#[ignore = "needs the servers of ssh-test-servers.sh"]
fn a_launcher_that_writes_much_ends_when_its_output_is_dropped() {
  on_each(|server| async move {
    let session = server.session().await;
    let file = temporary_file(&session).await;
    let writes = format!("head -c {} /dev/zero; ", 4 * SSH_WINDOW_BYTES);
    let child = spawn(&session, &launcher("launcher-3014", &file, &writes)).await;
    let mut stdout = child.stdout();
    assert_eq!(line(&mut stdout).await, "ready");
    drop((stdout, child.stderr()));
    child.close_stdin().await.expect("the end of stdin");
    assert_eq!(child.status().await, Ok(code(0)));
    assert_eq!(take(&session, &file).await, "launcher-3014\n");
  });
}

/// OpenSSH hangs a terminal up when its channel closes, and Dropbear does not.
#[test]
#[ignore = "needs the servers of ssh-test-servers.sh"]
fn a_program_with_a_terminal_ends_with_a_hangup_before_the_close() {
  on_each(|server| async move {
    let session = server.session().await;
    let pty = Pty::new(80, 24, None).expect("a size");
    let options = CommandOptions { shell: shell(&[], Some(pty)), ..Default::default() };
    // A session of its own: Dropbear 2022.83 can refuse a search that starts
    // as the program ends.
    let its_session = server.session().await;
    let child = spawn_with(&its_session, "echo ready; exec sleep 3015", options).await.expect("it runs");
    assert_eq!(line(&mut child.stdout()).await.trim_end(), "ready");
    child.signal("SIGHUP").expect("a signal");
    child.close();
    assert_gone(&session, "sleep 3015").await;
  });
}

/// The requests go out before the end of the session.
#[test]
#[ignore = "needs the servers of ssh-test-servers.sh"]
fn a_program_that_is_killed_as_the_session_closes_is_gone() {
  on_each(|server| async move {
    let session = server.session().await;
    let child = spawn(&session, "echo ready; exec sleep 3006").await;
    assert_eq!(line(&mut child.stdout()).await, "ready");
    child.kill();
    session.close();
    assert_gone(&server.session().await, "sleep 3006").await;
  });
}

#[test]
#[ignore = "needs the servers of ssh-test-servers.sh"]
fn a_dropped_program_lives_on_at_a_real_server() {
  on_each(|server| async move {
    let session = server.session().await;
    let child = spawn(&session, "echo ready; exec sleep 3007").await;
    assert_eq!(line(&mut child.stdout()).await, "ready");
    drop(child);
    while session.channels() > 0 {
      tokio::time::sleep(LOOK_AGAIN).await;
    }
    assert_eq!(running(&session, "sleep 3007").await, 1);
    end(&session, "sleep 3007").await;
  });
}

// ---- The login -------------------------------------------------------------------------

#[test]
#[ignore = "needs the servers of ssh-test-servers.sh"]
fn a_real_server_takes_the_password_and_no_other() {
  on_each(|server| async move {
    let session = passed(server.log_in(password(&setting("SSH_TEST_PASSWORD"))).await);
    assert_eq!(session.info().auth_method, AuthMethod::Password);
    answers(&session).await;
    let error = failed(server.log_in(password("a wrong password")).await, SshErrorCode::Auth);
    assert!(methods(&error).contains(&"password"), "{error:?}");
  });
}

/// The challenges of a keyboard-interactive login, each prompt answered with
/// `answer`, and its result.
async fn answer(server: &Server, answer: &str) -> (Vec<Challenge>, Result<Session, SshError>) {
  let mut connecting = connect_to(server.address, server.options(Auth::KeyboardInteractive));
  let mut asked = Vec::new();
  loop {
    match connecting.next().await {
      Step::Challenge(challenge, give) => {
        give.give(challenge.prompts.iter().map(|_| answer.to_string()).collect());
        asked.push(challenge);
      }
      Step::HostKey(..) => panic!("the login asks for the host key"),
      Step::Done(result) => return (asked, result),
    }
  }
}

/// PAM asks for the password, and OpenSSH then sends a last question without
/// a prompt or a text. The app does not see that one.
#[test]
#[ignore = "needs the servers of ssh-test-servers.sh"]
fn a_keyboard_interactive_login_answers_pam() {
  run(async {
    let server = Server::openssh();
    let (asked, result) = answer(&server, &setting("SSH_TEST_PASSWORD")).await;
    let session = passed(result);
    assert_eq!(session.info().auth_method, AuthMethod::KeyboardInteractive);
    let prompts: Vec<_> = asked.iter().flat_map(|challenge| &challenge.prompts).collect();
    assert_eq!((asked.len(), prompts.len()), (1, 1), "{asked:?}");
    assert!(prompts[0].text.contains("Password") && !prompts[0].echo, "{asked:?}");
    answers(&session).await;

    let (_, result) = answer(&server, "a wrong password").await;
    let error = failed(result, SshErrorCode::Auth);
    assert!(methods(&error).contains(&"keyboard-interactive"), "{error:?}");

    // Dropbear has no such login.
    let (asked, result) = answer(&Server::dropbear(), "").await;
    let error = failed(result, SshErrorCode::Auth);
    assert!(asked.is_empty() && !methods(&error).contains(&"keyboard-interactive"), "{error:?}");
  });
}

#[test]
#[ignore = "needs the servers of ssh-test-servers.sh"]
fn a_generated_key_logs_in_once_the_server_knows_it() {
  on_each(|server| async move {
    let session = server.session().await;
    let edit = async |line: &str, stdin: String| {
      let options = CommandOptions { stdin: Some(stdin.into()), ..Default::default() };
      assert_eq!(output(&session, line, options).await.expect("it runs").exit, code(0));
    };
    for key_type in [KeyType::Ed25519, KeyType::EcdsaP256] {
      let key = generate_key(key_type, "a test").expect("a key");
      let error = failed(server.log_in(private_key(&key.private_key, None)).await, SshErrorCode::Auth);
      assert!(methods(&error).contains(&"publickey"), "{error:?}");

      edit("cat >> ~/.ssh/authorized_keys", format!("{}\n", key.info.public_key)).await;
      let own = passed(server.log_in(private_key(&key.private_key, None)).await);
      assert_eq!(own.info().auth_method, AuthMethod::PublicKey);
      answers(&own).await;
      // The file is as before for the next run.
      edit("sed -i '$d' ~/.ssh/authorized_keys", String::new()).await;
    }
  });
}

#[test]
#[ignore = "needs the servers of ssh-test-servers.sh"]
fn a_real_server_with_another_key_is_refused() {
  let (openssh, dropbear) = (Server::openssh(), Server::dropbear());
  run(async {
    for (address, pinned, sent) in [(openssh.address, &dropbear, &openssh), (dropbear.address, &openssh, &dropbear)] {
      let error = failed(result(connect_to(address, pinned.options(user_key()))).await, SshErrorCode::HostKey);
      assert_eq!(error.host_key.expect("the key it sent").fingerprint, sent.host_key);
    }
  });
}

// ---- Connections through a server ------------------------------------------------------

#[test]
#[ignore = "needs the servers of ssh-test-servers.sh"]
fn a_jump_goes_through_one_real_server_to_the_other() {
  let jump = |first: Server, last: Server| async move {
    let below = first.session().await;
    let host = last.address.ip().to_string();
    let stream = below.connect(&host, last.address.port()).expect("an address").await.expect("a connection");
    let io = stream.take("connectOver").await.expect("a fresh stream");
    let session = passed(result(connect_over(Carrier::Ssh(io), last.options(user_key()))).await);
    assert_eq!((session.info().remote_address, &session.info().host_key.fingerprint), (None, &last.host_key));
    assert_echoes(&session).await;
    answers(&below).await;
    below.close();
    tokio::time::timeout(TEST_MAX, session.closed()).await.expect("it ends").expect("with an error");
  };
  run(jump(Server::openssh(), Server::dropbear()));
  run(jump(Server::dropbear(), Server::openssh()));
}

#[test]
#[ignore = "needs the servers of ssh-test-servers.sh"]
fn a_connection_that_a_real_server_cannot_make_is_refused() {
  /// Nothing listens here (tcpmux).
  const CLOSED_PORT: u16 = 1;
  on_each(|server| async move {
    let session = server.session().await;
    for (host, port) in [("127.0.0.1", CLOSED_PORT), ("no-such-host.invalid", 22)] {
      let error = session.connect(host, port).expect("an address").await.err().expect("a refusal");
      assert_eq!(error.code, SshErrorCode::Refused);
    }
    answers(&session).await;
  });
}
