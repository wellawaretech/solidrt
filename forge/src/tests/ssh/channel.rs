use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use bytes::Bytes;
use russh::keys::ssh_encoding::{Decode, Decoder};
use russh::{ChannelId, Sig};

use super::session::{
  connect_to, options, passed, password, password_server, pins, relayed, relayed_with, result, server, session,
  PASSWORD, SLACK,
};
use super::{bytes, run};
use crate::ssh::channel::state::KILL_AGAIN_DIVISOR;
use crate::ssh::channel::{Backlog, Buffer, Channels, SIGNALS};
use crate::ssh::test_program::{pattern, PATTERN_BYTES};
use crate::ssh::test_server::{Fault, LoginRule, ServerOptions, TestServer};
use crate::ssh::{
  Child, CommandOptions, CommandOutput, Exit, KeepAlive, OutputError, Pty, Session, ShellOptions, SshError,
  SshErrorCode, StderrOverflow, UnreadLimits, SSH_UNREAD_MAX_BYTES, SSH_WINDOW_BYTES,
};
use crate::stream::{read_to_end, ByteStream};

pub(super) const MIB: usize = 1024 * 1024;

/// More than an unread stdout holds, and less than it takes from the server:
/// the program ends, and its last messages stay in russh's queue.
const HELD_BYTES: usize = SSH_UNREAD_MAX_BYTES + 3 * SSH_WINDOW_BYTES as usize / 4;

/// Far more than a channel takes from a program that nobody reads.
const ENDLESS_BYTES: usize = 16 * MIB;

/// A count that stays the same over this many round trips has stopped.
const STILL_ROUNDS: u32 = 50;

/// The pause between two of them.
const STILL_PAUSE: Duration = Duration::from_millis(2);

/// More than the round trips add to what the server received.
const STILL_BYTES: usize = 32 * 1024;

/// How often a test repeats what two tasks can do in either order.
const RACE_ROUNDS: usize = 20;

/// A wait that no test sees the end of.
pub(super) const FOREVER: Duration = Duration::from_secs(3600);

pub(super) fn code(code: u32) -> Exit {
  Exit { code: Some(code), signal: None }
}

pub(super) fn signal(name: &str) -> Exit {
  Exit { code: None, signal: Some(name.into()) }
}

pub(super) fn channel_id(number: u32) -> ChannelId {
  let bytes = number.to_be_bytes();
  ChannelId::decode(&mut Decoder::new(&bytes[..]).expect("a reader")).expect("an id")
}

/// A server that differs in `change` from the one with a password.
pub(super) fn server_with(change: impl FnOnce(&mut ServerOptions)) -> TestServer {
  let mut options = ServerOptions { rules: vec![LoginRule::Password(PASSWORD.into())], ..Default::default() };
  change(&mut options);
  server(options)
}

pub(super) async fn spawn_with(session: &Session, line: &str, options: CommandOptions) -> Result<Child, SshError> {
  session.command(line, options).expect("a command").spawn().await
}

pub(super) async fn spawn(session: &Session, line: &str) -> Child {
  spawn_with(session, line, CommandOptions::default()).await.expect("the command runs")
}

pub(super) async fn output(
  session: &Session,
  line: &str,
  options: CommandOptions,
) -> Result<CommandOutput, OutputError> {
  session.command(line, options).expect("a command").output().await
}

pub(super) fn shell(env: &[(&str, &str)], pty: Option<Pty>) -> ShellOptions {
  let env = env.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect();
  ShellOptions::new(env, pty, UnreadLimits::default()).expect("the options")
}

pub(super) async fn next(stream: &mut ByteStream) -> Option<std::io::Result<Bytes>> {
  std::future::poll_fn(|cx| stream.as_mut().poll_next(cx)).await
}

pub(super) async fn all(stream: ByteStream) -> Vec<u8> {
  read_to_end(stream, None).await.expect("the stream ends well")
}

/// What a stream gives before it fails, and the error.
pub(super) async fn until_error(mut stream: ByteStream) -> (Vec<u8>, std::io::Error) {
  let mut data = Vec::new();
  loop {
    match next(&mut stream).await.expect("an error at the end") {
      Ok(part) => data.extend_from_slice(&part),
      Err(error) => {
        assert!(next(&mut stream).await.is_none(), "nothing comes after the error");
        return (data, error);
      }
    }
  }
}

/// The next line of `stream`.
pub(super) async fn line(stream: &mut ByteStream) -> String {
  let mut line = Vec::new();
  while !line.ends_with(b"\n") {
    line.extend_from_slice(&next(stream).await.expect("a line").expect("a line"));
  }
  String::from_utf8(line).expect("text").trim_end().to_string()
}

pub(super) async fn answers(session: &Session) {
  session.russh().send_ping().await.expect("the session goes on");
  let done = output(session, "say here", CommandOptions::default()).await.expect("another command runs");
  assert_eq!(done.stdout, b"here\n");
}

/// A session whose stderr waits this long for a reader.
pub(super) async fn session_waiting(server: &TestServer, stderr_wait: Duration) -> Session {
  let mut options = options(vec![password(PASSWORD)], pins(server));
  options.stderr_wait = stderr_wait;
  passed(result(connect_to(server.address(), options)).await)
}

/// What `count` stops at, with the session in use meanwhile. Under load it
/// can answer too early, which makes a test weaker, not wrong.
async fn stops_at(session: &Session, count: impl Fn() -> usize) -> usize {
  let mut last = count();
  let mut same = 0;
  while same < STILL_ROUNDS {
    session.russh().send_ping().await.expect("the session goes on");
    tokio::time::sleep(STILL_PAUSE).await;
    let now = count();
    same = if now == last { same + 1 } else { 0 };
    last = now;
  }
  last
}

#[track_caller]
pub(super) fn assert_same(got: &[u8], wanted: &[u8]) {
  assert_eq!(got.len(), wanted.len());
  assert!(got == wanted, "other bytes came back");
}

/// Reads `count` bytes to the end of `stream`: `period` again and again. It
/// keeps none of them, since blocks of many MiB hold up the page faults of
/// every other test.
pub(super) async fn assert_repeats(mut stream: ByteStream, period: &[u8], count: usize) {
  let mut at = 0;
  while let Some(part) = next(&mut stream).await {
    let mut part = &part.expect("the stream ends well")[..];
    while !part.is_empty() {
      let from = at % period.len();
      let len = part.len().min(period.len() - from);
      assert!(part[..len] == period[from..from + len], "other bytes came back after {at}");
      at += len;
      part = &part[len..];
    }
  }
  assert_eq!(at, count);
}

/// `count` bytes without a short period.
pub(super) fn many(count: usize) -> Vec<u8> {
  let part = bytes(MIB + 1, 7);
  part.iter().copied().cycle().take(count).collect()
}

// ---- Data and exit -----------------------------------------------------------------

/// The server's program writes before it reads on, and neither russh reads
/// during a write.
#[test]
fn data_goes_through_a_program_that_echoes() {
  run(async {
    let server = password_server();
    let session = session(&server).await;
    let child = spawn(&session, "cat; exit 0").await;
    let (data, times) = (many(2 * MIB + 1), 32);
    let write = async {
      for _ in 0..times {
        child.write(data.clone()).await.expect("the write goes through");
      }
      child.close_stdin().await.expect("stdin ends");
    };
    tokio::join!(assert_repeats(child.stdout(), &data, times * data.len()), write);
    assert_eq!(child.status().await, Ok(code(0)));
  });
}

#[test]
fn output_gives_both_streams_and_the_exit() {
  run(async {
    let server = password_server();
    let session = session(&server).await;
    let done = output(&session, "out 100; err 70000; exit 3", CommandOptions::default()).await.expect("it runs");
    assert_eq!(done, CommandOutput { exit: code(3), stdout: pattern(100), stderr: pattern(70000) });
    assert!(!done.exit.success());
    let missing = output(&session, "nothing", CommandOptions::default()).await.expect("it runs");
    assert_eq!((missing.exit, &missing.stderr[..]), (code(127), &b"nothing: not found\n"[..]));
  });
}

#[test]
fn output_sends_its_stdin_and_ends_it() {
  run(async {
    let server = password_server();
    let session = session(&server).await;
    let data = many(3 * MIB);
    let options = CommandOptions { stdin: Some(data.clone()), ..Default::default() };
    let done = output(&session, "cat; exit 0", options).await.expect("it runs");
    assert_same(&done.stdout, &data);
    let done = output(&session, "drain; exit 0", CommandOptions::default()).await.expect("it runs");
    assert_eq!(done.stdout, b"0\n", "stdin ends without the option too");
    // A program that ends before it read its stdin.
    let options = CommandOptions { stdin: Some(data), ..Default::default() };
    let done = output(&session, "exit 4", options).await.expect("it runs");
    assert_eq!(done.exit, code(4));
  });
}

#[test]
fn the_stdin_option_goes_first_and_spawn_leaves_stdin_open() {
  run(async {
    let server = password_server();
    let session = session(&server).await;
    let first = many(MIB);
    let options = CommandOptions { stdin: Some(first.clone()), ..Default::default() };
    let child = spawn_with(&session, "cat", options).await.expect("it runs");
    let write = async {
      child.write(b"second".to_vec()).await.expect("stdin is open");
      child.close_stdin().await.expect("stdin ends");
    };
    let (back, ()) = tokio::join!(all(child.stdout()), write);
    assert_same(&back, &[&first[..], b"second"].concat());
  });
}

#[test]
fn a_channel_that_closes_without_a_report_ends_with_nothing() {
  run(async {
    let server = password_server();
    let session = session(&server).await;
    let child = spawn(&session, "say bye; quit").await;
    assert_eq!(all(child.stdout()).await, b"bye\n");
    assert_eq!(child.status().await, Ok(Exit::default()));
    assert!(!Exit::default().success());
  });
}

// ---- One slow reader ------------------------------------------------------------------

/// It holds stdout back for the wait, once in the channel and not once for
/// each message.
#[test]
fn an_unread_stderr_fails_and_stdout_goes_on() {
  run(async {
    let server = password_server();
    let wait = Duration::from_secs(4);
    let session = session_waiting(&server, wait).await;
    let started = Instant::now();
    // The second flood is at least 8 windows, and a message holds no more
    // than one.
    let flood = 16 * MIB;
    let child = spawn(&session, &format!("err {flood}; say one; err {flood}; say two; exit 0")).await;
    let mut stdout = child.stdout();
    assert_eq!(line(&mut stdout).await, "one");
    assert!(started.elapsed() >= wait, "{:?}", started.elapsed());
    let started = Instant::now();
    assert_eq!(line(&mut stdout).await, "two");
    assert!(started.elapsed() < 6 * wait, "{:?}", started.elapsed());
    assert_eq!(child.status().await, Ok(code(0)));
    let (held, error) = until_error(child.stderr()).await;
    assert!(held.len() >= SSH_UNREAD_MAX_BYTES, "{}", held.len());
    assert!(held.len() <= SSH_UNREAD_MAX_BYTES + SSH_WINDOW_BYTES as usize, "{}", held.len());
    assert_same(&held, &pattern(held.len()));
    assert_eq!(error.downcast::<StderrOverflow>().expect("its own type"), StderrOverflow { max: SSH_UNREAD_MAX_BYTES });
  });
}

/// An app that is busy after the start reads what came meanwhile.
#[test]
fn a_late_first_reader_of_stderr_loses_nothing() {
  run(async {
    let server = password_server();
    let session = session_waiting(&server, FOREVER).await;
    let count = 3 * MIB;
    let child = spawn(&session, &format!("err {count}; out 5; exit 0")).await;
    // Until it is full, and a message waits for room.
    let held = stops_at(&session, || child.unread().1).await;
    assert!(held <= SSH_UNREAD_MAX_BYTES + SSH_WINDOW_BYTES as usize, "{held}");
    assert_same(&all(child.stderr()).await, &pattern(count));
    assert_eq!(all(child.stdout()).await, pattern(5));
  });
}

/// What `stderr.cancel()` does: nothing waits for it.
#[test]
fn a_dropped_stderr_holds_nothing_back() {
  run(async {
    let server = password_server();
    let session = session_waiting(&server, FOREVER).await;
    let child = spawn(&session, &format!("err {ENDLESS_BYTES}; out 5; exit 0")).await;
    drop(child.stderr());
    assert_eq!(all(child.stdout()).await, pattern(5));
    assert_eq!(child.status().await, Ok(code(0)));
  });
}

/// A program with much stderr is no fault of an app that reads it.
#[test]
fn a_slow_reader_of_stderr_loses_nothing() {
  run(async {
    let server = password_server();
    let session = session_waiting(&server, FOREVER).await;
    let count = 12 * MIB;
    let child = spawn(&session, &format!("err {count}; out 5; exit 0")).await;
    let mut stderr = child.stderr();
    let mut data = Vec::new();
    while let Some(part) = next(&mut stderr).await {
      data.extend_from_slice(&part.expect("nothing is lost"));
      if data.len() < count / 2 {
        // Until the buffer is full, and the rest waits.
        stops_at(&session, || child.unread().1).await;
      }
    }
    assert_same(&data, &pattern(count));
    assert_eq!(all(child.stdout()).await, pattern(5));
  });
}

/// A reader that stopped holds stdout back for the wait, and no longer.
#[test]
fn a_stderr_that_is_read_no_more_lets_stdout_go() {
  run(async {
    let server = password_server();
    // Longer than the flood itself takes.
    let wait = Duration::from_secs(2);
    let session = session_waiting(&server, wait).await;
    let child = spawn(&session, &format!("warn ready; signalled; err {}; out 5; exit 0", 3 * MIB)).await;
    let mut stderr = child.stderr();
    assert_eq!(line(&mut stderr).await, "ready");
    let started = Instant::now();
    child.signal("SIGUSR1").expect("a signal");
    assert_eq!(all(child.stdout()).await, pattern(5));
    assert!(started.elapsed() >= wait, "{:?}", started.elapsed());
    let (held, _) = until_error(stderr).await;
    assert_same(&held, &pattern(held.len()));
  });
}

#[test]
fn an_unread_stdout_holds_nothing_else() {
  run(async {
    let server = password_server();
    let session = session(&server).await;
    let child = spawn(&session, &format!("out {HELD_BYTES}; exit 7")).await;
    assert_eq!(child.status().await, Ok(code(7)));
    let endless = spawn(&session, &format!("out {ENDLESS_BYTES}")).await;
    answers(&session).await;
    let held = stops_at(&session, || endless.unread().0).await;
    assert!(held <= SSH_UNREAD_MAX_BYTES + SSH_WINDOW_BYTES as usize, "{held}");
    // It was held, not lost.
    assert_same(&all(child.stdout()).await, &pattern(HELD_BYTES));
    assert_repeats(endless.stdout(), &pattern(PATTERN_BYTES), ENDLESS_BYTES).await;
  });
}

/// What `stdout.cancel()` does.
#[test]
fn a_dropped_stdout_frees_the_program() {
  run(async {
    let server = password_server();
    let session = session(&server).await;
    let child = spawn(&session, &format!("out {ENDLESS_BYTES}; warn done; exit 3")).await;
    let mut stdout = child.stdout();
    next(&mut stdout).await.expect("data").expect("data");
    drop(stdout);
    assert_eq!(all(child.stderr()).await, b"done\n");
    assert_eq!(child.status().await, Ok(code(3)));
  });
}

#[test]
fn a_second_view_of_a_stream_goes_on_where_the_first_was() {
  run(async {
    let server = password_server();
    let session = session(&server).await;
    let child = spawn(&session, &format!("out {}; exit 0", 4 * MIB)).await;
    let mut first = child.stdout();
    let part = next(&mut first).await.expect("data").expect("data");
    let second = child.stdout();
    assert!(next(&mut first).await.is_none(), "the first view is over");
    drop(first);
    assert_same(&[&part[..], &all(second).await].concat(), &pattern(4 * MIB));
  });
}

#[test]
fn a_write_waits_while_the_window_is_full() {
  run(async {
    let server = password_server();
    let session = session(&server).await;
    let count = 4 * SSH_WINDOW_BYTES as usize;
    let child = spawn(&session, "signalled; drain; exit 0").await;
    let before = server.record().received;
    let write = tokio::spawn(child.write(many(count)));
    // All of the window went out, and the program did not read any of it.
    server.until(|record| record.received >= before + SSH_WINDOW_BYTES as usize).await;
    assert!(!write.is_finished());
    child.signal("SIGUSR1").expect("a signal");
    write.await.expect("the task").expect("the write goes on");
    child.close_stdin().await.expect("stdin ends");
    assert_eq!(all(child.stdout()).await, format!("{count}\n").as_bytes());
  });
}

/// The server answers this stdin with 512 window adjusts and more, and each
/// one takes a slot of a queue that nobody empties.
#[test]
fn stdin_goes_on_beside_a_held_stdout() {
  run(async {
    let server = server_with(|options| options.window = 64 * 1024);
    let session = session(&server).await;
    let child = spawn(&session, &format!("out {HELD_BYTES}; drain; exit 9")).await;
    let part = many(MIB);
    for _ in 0..32 {
      child.write(part.clone()).await.expect("the write goes through");
    }
    child.close_stdin().await.expect("stdin ends");
    assert_eq!(child.status().await, Ok(code(9)));
    answers(&session).await;
    let stdout = all(child.stdout()).await;
    assert!(stdout.ends_with(format!("{}\n", 32 * MIB).as_bytes()));
  });
}

/// More adjusts than there are slots: stdin waits for stdout to be read, and
/// everything else goes on.
#[test]
fn stdin_waits_when_a_held_stdout_leaves_no_slots() {
  run(async {
    // One adjust for each few hundred bytes.
    let server = server_with(|options| options.window = 1024);
    let session = session(&server).await;
    let child = spawn(&session, &format!("out {HELD_BYTES}; drain; exit 9")).await;
    let count = 16 * MIB;
    let before = server.record().received;
    let write = tokio::spawn(child.write(many(count)));
    server.until(|record| record.received >= before + count / 8).await;
    // Without the gate all of it goes out, and the queue is full of adjusts.
    let received = STILL_BYTES * stops_at(&session, || server.record().received / STILL_BYTES).await;
    assert!(received < before + count * 3 / 4, "{received}");
    answers(&session).await;
    assert!(!write.is_finished());
    let end = async {
      write.await.expect("the task").expect("the write goes on");
      child.close_stdin().await.expect("stdin ends");
    };
    let (stdout, ()) = tokio::join!(all(child.stdout()), end);
    assert!(stdout.ends_with(format!("{count}\n").as_bytes()));
  });
}

/// russh drops an adjust that finds no slot, so not each one is taken back.
#[test]
fn an_empty_queue_has_no_adjusts() {
  run(async {
    let adjusts = Backlog::default();
    // One before the channel was known.
    adjusts.one_less();
    for _ in 0..3 {
      adjusts.one_more();
    }
    adjusts.one_less();
    adjusts.at_most(2).await;
    let waits = tokio::time::timeout(Duration::from_millis(50), adjusts.at_most(1)).await;
    assert!(waits.is_err(), "two are left");
    tokio::join!(adjusts.at_most(0), async { adjusts.none() });
  });
}

/// Many small messages take about as much memory as their bytes.
#[test]
fn small_messages_join_in_a_buffer() {
  let mut buffer = Buffer::default();
  let large = Bytes::from(bytes(100_000, 3));
  let data = bytes(200_000, 4);
  for byte in data.chunks(1) {
    buffer.push(Bytes::copy_from_slice(byte));
  }
  buffer.push(large.clone());
  buffer.push(Bytes::from_static(b"end"));
  let parts: Vec<_> = std::iter::from_fn(|| buffer.pop()).collect();
  assert!(parts.len() < 10, "{}", parts.len());
  assert_same(&parts.concat(), &[&data[..], &large, b"end"].concat());
}

// ---- Bounds of a command ---------------------------------------------------------------

#[test]
fn an_output_over_its_bound_kills_the_program() {
  run(async {
    let server = password_server();
    let session = session(&server).await;
    for (closed, (stream, line)) in [("stdout", "out 1001; hang"), ("stderr", "err 1001; hang")].into_iter().enumerate()
    {
      let options = CommandOptions { max_output: 1000, ..Default::default() };
      let error = output(&session, line, options).await.expect_err("it is too large");
      assert_eq!(error, OutputError::TooLarge { stream, max: 1000 });
      let signals = server.until(|record| record.closed == closed + 1).await.signals;
      assert_eq!(signals, vec!["SIGKILL"; closed + 1]);
    }
    let options = CommandOptions { max_output: 1000, ..Default::default() };
    output(&session, "out 1000; err 1000; exit 0", options).await.expect("each one has the whole bound");
    answers(&session).await;
  });
}

#[test]
fn a_timeout_kills_the_program() {
  run(async {
    let server = password_server();
    let session = session(&server).await;
    let options = CommandOptions { timeout: Some(Duration::from_millis(50)), ..Default::default() };
    let error = output(&session, "hang", options.clone()).await.expect_err("it takes too long");
    let OutputError::Ssh(error) = error else { panic!("{error}") };
    assert_eq!(error.code, SshErrorCode::Timeout);
    let record = server.until(|record| record.closed == 1).await;
    // On a machine under load the program may not run yet.
    assert_eq!(record.signals, vec!["SIGKILL"; record.commands.len()]);

    let child = spawn_with(&session, "hang", options).await.expect("it runs");
    assert_eq!(child.status().await, Ok(Exit::default()));
    assert_eq!(all(child.stdout()).await, b"");
    let record = server.until(|record| record.closed == 2).await;
    assert_eq!(record.signals, vec!["SIGKILL"; record.commands.len()]);
    answers(&session).await;
  });
}

#[test]
fn a_dropped_output_closes_the_channel() {
  run(async {
    let server = password_server();
    let session = session(&server).await;
    let running = tokio::spawn(session.command("hang", CommandOptions::default()).expect("a command").output());
    server.until(|record| record.commands == ["hang"]).await;
    running.abort();
    let signals = server.until(|record| record.closed == 1).await.signals;
    assert!(signals.is_empty(), "a program that nobody waits for can go on");
    answers(&session).await;
  });
}

#[test]
fn kill_closes_the_channel_and_not_the_session() {
  run(async {
    let server = password_server();
    let session = session(&server).await;
    // One that sends, one that waits for a stdin, and one with a write that
    // waits for window.
    let sends = spawn(&session, &format!("out {ENDLESS_BYTES}")).await;
    let waits = spawn(&session, "say ready; drain").await;
    let hangs = spawn(&session, "hang").await;
    let write = tokio::spawn(hangs.write(many(2 * SSH_WINDOW_BYTES as usize)));
    let mut stdout = waits.stdout();
    assert_eq!(line(&mut stdout).await, "ready");
    for (closed, child) in [&sends, &waits, &hangs].into_iter().enumerate() {
      child.kill();
      let error = child.write(b"more".to_vec()).await.expect_err("the bytes would be lost");
      assert_eq!(error.code, SshErrorCode::Refused);
      assert!(error.message.ends_with("the channel is closed"), "{error}");
      assert_eq!(child.status().await, Ok(Exit::default()));
      server.until(|record| record.closed == closed + 1).await;
    }
    assert!(next(&mut stdout).await.is_none(), "the stream ends");
    let error = write.await.expect("the task").expect_err("nobody takes it");
    assert_eq!(error.code, SshErrorCode::Refused);
    waits.close_stdin().await.expect("nothing is left to end");
    // One that said how it ended, and goes on.
    let ended = spawn(&session, "exit 5; hang").await;
    assert_eq!(ended.status().await, Ok(code(5)));
    ended.kill();
    assert_eq!(ended.status().await, Ok(code(5)));
    // The ones above, and none for the one that ended.
    assert_eq!(server.until(|record| record.closed == 4).await.signals, ["SIGKILL"; 3]);
    answers(&session).await;
    // Nothing is kept of the closed channels, and none counts for the
    // read-ahead.
    let credit = session.credit();
    while credit.load(Ordering::Relaxed) > 0 || session.channels() > 0 {
      tokio::time::sleep(Duration::from_millis(1)).await;
    }
  });
}

/// The program gets no signal, from `close`, from what the app calls after it
/// or from its timeout, and nobody waits for its end.
#[test]
fn close_leaves_the_program_alone_and_the_session_open() {
  // Long enough to see that nothing waits for it, and short enough to fail.
  const WAIT: Duration = Duration::from_secs(5);
  const TIMEOUT: Duration = Duration::from_millis(300);
  run(async {
    let server = password_server();
    let session = session_killing(&server, WAIT, WAIT).await;
    let options = CommandOptions { timeout: Some(TIMEOUT), ..Default::default() };
    let child = spawn_with(&session, "say ready; stubborn; hang", options).await.expect("it runs");
    let mut stdout = child.stdout();
    assert_eq!(line(&mut stdout).await, "ready");
    let write = tokio::spawn(child.write(many(2 * SSH_WINDOW_BYTES as usize)));
    let started = Instant::now();
    child.close();
    child.close();
    child.kill();
    child.signal("SIGTERM").expect("a name that SSH has");
    child.signal("SIGNOPE").expect_err("a name that SSH does not have");
    assert_eq!(child.status().await, Ok(Exit::default()));
    assert!(next(&mut stdout).await.is_none(), "the stream ends");
    assert_eq!(write.await.expect("the task").expect_err("nobody takes it").code, SshErrorCode::Refused);
    answers(&session).await;
    assert!(started.elapsed() < WAIT, "the next program waited");
    tokio::time::sleep(TIMEOUT).await;
    assert!(server.until(|record| record.closed >= 1).await.signals.is_empty());
    // One that said how it ended, and goes on.
    let ended = spawn(&session, "exit 5; hang").await;
    assert_eq!(ended.status().await, Ok(code(5)));
    ended.close();
    assert_eq!(ended.status().await, Ok(code(5)));
    while session.channels() > 0 {
      tokio::time::sleep(Duration::from_millis(1)).await;
    }
    assert!(server.record().signals.is_empty());
  });
}

#[test]
fn close_sends_the_signals_before_it() {
  run(async {
    let server = password_server();
    let session = session(&server).await;
    for round in 1..=RACE_ROUNDS {
      let child = spawn(&session, "hang").await;
      child.signal("SIGHUP").expect("a signal");
      child.close();
      let signals = server.until(|record| record.closed == round).await.signals;
      assert_eq!(signals, vec!["SIGHUP"; round]);
    }
  });
}

/// The names that the app sent go first, in their order, and the close comes
/// last: the record is whole when it does.
#[test]
fn kill_sends_the_signals_before_it_and_then_its_own() {
  run(async {
    let server = password_server();
    let session = session(&server).await;
    let mut wanted = Vec::new();
    for round in 1..=RACE_ROUNDS {
      let child = spawn(&session, "hang").await;
      child.signal("SIGTERM").expect("a signal");
      child.signal("SIGUSR1").expect("a signal");
      child.kill();
      child.kill();
      assert_eq!(child.status().await, Ok(Exit::default()));
      wanted.extend(["SIGTERM", "SIGUSR1", "SIGKILL"]);
      assert_eq!(server.until(|record| record.closed == round).await.signals, wanted);
    }
  });
}

/// A program can be meant to go on without its handle.
#[test]
fn a_dropped_program_gets_its_signals_and_no_other() {
  run(async {
    let server = password_server();
    let session = session(&server).await;
    drop(spawn(&session, "hang").await);
    assert!(server.until(|record| record.closed == 1).await.signals.is_empty());
    for round in 1..=RACE_ROUNDS {
      let child = spawn(&session, "hang").await;
      child.signal("SIGHUP").expect("a signal");
      drop(child);
      let signals = server.until(|record| record.closed == round + 1).await.signals;
      assert_eq!(signals, vec!["SIGHUP"; round]);
    }
  });
}

/// The end of the session overtakes none of them.
#[test]
fn a_close_of_the_session_sends_the_signals_first() {
  run(async {
    let server = password_server();
    for round in 1..=RACE_ROUNDS {
      let session = session(&server).await;
      let (killed, signalled) = (spawn(&session, "hang").await, spawn(&session, "hang").await);
      killed.signal("SIGTERM").expect("a signal");
      killed.kill();
      signalled.signal("SIGINT").expect("a signal");
      session.close();
      assert_eq!(session.closed().await, None);
      let signals = server.until(|record| (record.connections, record.open) == (round, 0)).await.signals;
      let count = |name: &str| signals.iter().filter(|signal| *signal == name).count();
      assert_eq!((count("SIGTERM"), count("SIGKILL"), count("SIGINT")), (round, round, round), "{signals:?}");
    }
  });
}

/// A session whose next program waits `wait` for a killed one, which keeps its
/// channel for `linger`.
async fn session_killing(server: &TestServer, wait: Duration, linger: Duration) -> Session {
  let mut options = options(vec![password(PASSWORD)], pins(server));
  (options.wait_for_killed, options.killed_linger) = (wait, linger);
  passed(result(connect_to(server.address(), options)).await)
}

/// A server can lose a signal that comes as the program starts.
#[test]
fn a_program_that_lost_its_kill_gets_another_one() {
  const WAIT: Duration = Duration::from_secs(1);
  run(async {
    let server = password_server();
    let session = session_killing(&server, WAIT, WAIT).await;
    let child = spawn(&session, "deaf; hang").await;
    child.signal("SIGTERM").expect("a signal");
    let started = Instant::now();
    child.kill();
    answers(&session).await;
    assert!(started.elapsed() >= WAIT / KILL_AGAIN_DIVISOR, "{:?}", started.elapsed());
    assert_eq!(server.record().signals, ["SIGTERM", "SIGKILL", "SIGKILL"]);
  });
}

/// The channel can stay open after the end: a program of its own holds the
/// output. Nothing waits for that, and nothing is signalled again.
#[test]
fn the_wait_for_a_killed_program_ends_with_the_report_of_its_end() {
  run(async {
    let server = password_server();
    let session = session_killing(&server, FOREVER, FOREVER).await;
    spawn(&session, "stubborn; signalled; exit 3; hang").await.kill();
    answers(&session).await;
    assert_eq!(server.record().signals, ["SIGKILL"]);
  });
}

/// A server can ignore the signal. The channel closes then all the same, and
/// the next program waits no longer than that. A connection waits for none.
#[test]
fn a_program_that_ignores_its_kill_loses_its_channel() {
  const WAIT: Duration = Duration::from_millis(300);
  run(async {
    let server = password_server();
    let session = session_killing(&server, WAIT, WAIT).await;
    let started = Instant::now();
    for _ in 0..2 {
      spawn(&session, "stubborn; hang").await.kill();
      session.connect("127.0.0.1", server.address().port()).expect("an address").await.expect("a connection");
    }
    // The second one waited for the first one, and the answer for both.
    answers(&session).await;
    assert!(started.elapsed() >= 2 * WAIT, "{:?}", started.elapsed());
    let record = server.record();
    assert_eq!((record.signals, record.commands.len()), (vec!["SIGKILL".to_string(); 4], 3));
    while session.channels() > 0 {
      tokio::time::sleep(Duration::from_millis(1)).await;
    }
  });
}

/// The program that ran last says goodbye for a moment too.
async fn assert_only_the_killed_one_is_left(session: &Session) {
  while session.channels() > 1 {
    tokio::time::sleep(Duration::from_millis(1)).await;
  }
  assert_eq!(session.channels(), 1);
}

/// That the next program does not wait shortens nothing for the killed one.
#[test]
fn a_program_that_does_not_wait_starts_beside_the_killed_one() {
  const LINGER: Duration = Duration::from_secs(1);
  run(async {
    let server = password_server();
    let session = session_killing(&server, Duration::ZERO, FOREVER).await;
    spawn(&session, "stubborn; hang").await.kill();
    answers(&session).await;
    assert_only_the_killed_one_is_left(&session).await;

    let session = session_killing(&server, Duration::ZERO, LINGER).await;
    let child = spawn(&session, "deaf; hang").await;
    let started = Instant::now();
    child.kill();
    answers(&session).await;
    let record = server.until(|record| record.signals.len() == 3).await;
    assert!(started.elapsed() >= LINGER / KILL_AGAIN_DIVISOR, "{:?}", started.elapsed());
    assert_eq!(record.signals, ["SIGKILL"; 3], "one for the first program, and two for the second");
  });
}

/// The time of the session holds. A killed program that is gone sooner ends
/// the wait.
#[test]
fn a_program_waits_as_long_as_the_session_says() {
  const SHORT: Duration = Duration::from_millis(300);
  run(async {
    let server = password_server();
    for (wait, linger) in [(SHORT, FOREVER), (FOREVER, SHORT)] {
      let session = session_killing(&server, wait, linger).await;
      let child = spawn(&session, "stubborn; hang").await;
      let started = Instant::now();
      child.kill();
      answers(&session).await;
      assert!(started.elapsed() >= SHORT, "{:?}", started.elapsed());
      if linger == FOREVER {
        assert_only_the_killed_one_is_left(&session).await;
      }
    }
  });
}

/// The next program starts as soon as the killed one is gone, and a program
/// that gets no signal can still end with its stdin.
#[test]
fn a_killed_program_that_ends_keeps_nobody_waiting() {
  run(async {
    let server = password_server();
    let session = session_killing(&server, FOREVER, FOREVER).await;
    for line in ["hang", "stubborn; drain; exit 0"] {
      spawn(&session, line).await.kill();
      answers(&session).await;
    }
  });
}

/// The close goes out also when the wait for the program is longer than the
/// time that a goodbye gets. The wait takes no time from the next program
/// either: the server gets all of it to open the channel.
#[test]
fn the_goodbye_of_a_killed_program_lasts_for_the_wait() {
  // Half of it is long for a machine under load, which opens a channel within
  // that time.
  const WAIT: Duration = Duration::from_secs(2);
  run(async {
    let server = password_server();
    let mut options = options(vec![password(PASSWORD)], pins(&server));
    options.open_timeout = WAIT / 2;
    (options.wait_for_killed, options.killed_linger) = (WAIT, WAIT);
    let session = passed(result(connect_to(server.address(), options)).await);
    let child = spawn(&session, "stubborn; hang").await;
    let started = Instant::now();
    child.kill();
    answers(&session).await;
    assert!(started.elapsed() >= WAIT, "{:?}", started.elapsed());
    while session.channels() > 0 {
      tokio::time::sleep(Duration::from_millis(1)).await;
    }
    session.russh().send_ping().await.expect("the session goes on");
    assert_eq!(server.record().closed, 1);
  });
}

/// The wait counts for the timeout of the command, which says so. The channel
/// of the program that was given up does not open later either.
#[test]
fn an_output_that_is_late_in_the_wait_starts_nothing() {
  const WAIT: Duration = Duration::from_secs(1);
  run(async {
    let server = password_server();
    let session = session_killing(&server, WAIT, WAIT).await;
    spawn(&session, "stubborn; hang").await.kill();
    let options = CommandOptions { timeout: Some(WAIT / 10), ..Default::default() };
    let error = output(&session, "say late", options).await.expect_err("it waits too long");
    assert!(matches!(&error, OutputError::Ssh(error) if error.code == SshErrorCode::Timeout), "{error}");
    assert!(error.to_string().contains("killed before it"), "{error}");
    let dropped = tokio::spawn(session.command("say late", CommandOptions::default()).expect("a command").spawn());
    tokio::task::yield_now().await;
    dropped.abort();
    // It waits for the same program, so the others would have had their turn.
    answers(&session).await;
    let record = server.record();
    assert_eq!((record.channels, record.commands.len()), (2, 2), "{:?}", record.commands);
  });
}

/// The server answers nothing any more, so the goodbye of the killed program
/// lasts. The next one waits for the time of the kill and no longer.
#[test]
fn the_wait_for_a_killed_program_is_shorter_than_its_goodbye() {
  const WAIT: Duration = Duration::from_millis(100);
  run(async {
    let server = password_server();
    let mut options = options(vec![password(PASSWORD)], pins(&server));
    options.open_timeout = FOREVER;
    (options.wait_for_killed, options.killed_linger) = (WAIT, WAIT);
    options.keep_alive = None;
    let (session, relay) = relayed_with(&server, options).await;
    let child = spawn(&session, "hang").await;
    relay.drop_link();
    child.kill();
    let options = CommandOptions { timeout: Some(10 * WAIT), ..Default::default() };
    let error = output(&session, "say late", options).await.expect_err("nobody answers");
    assert!(matches!(&error, OutputError::Ssh(error) if error.code == SshErrorCode::Timeout), "{error}");
    assert!(!error.to_string().contains("killed before it"), "{error}");
    assert_eq!(session.channels(), 1, "the goodbye goes on");
    session.close();
    relay.near_closes().await;
  });
}

/// russh's loop is stuck in a write, and its queue has no room for all of
/// the names. Nothing at the app waits for that, and the channel gives up
/// after the time of its goodbye.
#[test]
fn kill_waits_for_no_server() {
  // Long for a machine under load, which settles the kill before it.
  const GOODBYE: Duration = Duration::from_secs(2);
  run(async {
    let server = password_server();
    let mut options = options(vec![password(PASSWORD)], pins(&server));
    options.open_timeout = GOODBYE;
    options.killed_linger = Duration::ZERO;
    let (session, relay) = relayed_with(&server, options).await;
    let writes = spawn(&session, "hang").await;
    let child = spawn(&session, "hang").await;
    let write = tokio::spawn(writes.write(many(2 * SSH_WINDOW_BYTES as usize)));
    relay.drop_link();
    for name in SIGNALS {
      child.signal(name).expect("a signal");
    }
    let started = Instant::now();
    child.kill();
    assert_eq!(child.status().await, Ok(Exit::default()));
    assert_eq!(all(child.stdout()).await, b"");
    child.write(b"more".to_vec()).await.expect_err("the channel is closed");
    assert!(started.elapsed() < GOODBYE, "{:?}", started.elapsed());
    writes.kill();
    write.await.expect("the task").expect_err("nobody takes it");
    while session.channels() > 0 {
      tokio::time::sleep(Duration::from_millis(1)).await;
    }
    assert!(started.elapsed() < GOODBYE + SLACK, "{:?}", started.elapsed());
    session.close();
    relay.near_closes().await;
  });
}

/// The server is gone, and nobody knows it yet: the goodbye of the channel
/// gets no answer.
#[test]
fn kill_ends_a_write_without_the_server() {
  run(async {
    let server = password_server();
    let (session, relay) = relayed(&server, None).await;
    let child = spawn(&session, "hang").await;
    let write = tokio::spawn(child.write(many(2 * SSH_WINDOW_BYTES as usize)));
    server.until(|record| record.received > SSH_WINDOW_BYTES as usize).await;
    relay.drop_link();
    child.kill();
    let error = write.await.expect("the task").expect_err("nobody takes it");
    assert_eq!(error.code, SshErrorCode::Refused);
    session.close();
    relay.near_closes().await;
  });
}

#[test]
fn a_signal_reaches_the_program_and_its_end_names_it() {
  run(async {
    let server = password_server();
    let session = session(&server).await;
    // russh has no name of its own for the last one.
    for name in ["SIGTERM", "SIGKILL", "SIGUSR2"] {
      let child = spawn(&session, "signalled; die").await;
      child.signal(name).expect("a signal");
      assert_eq!(child.status().await, Ok(signal(name)));
    }
    let child = spawn(&session, "hang").await;
    for name in ["SIGSTOP", "SIGCONT", "TERM", ""] {
      let error = child.signal(name).expect_err("no signal of SSH");
      assert!(error.contains("SIGTERM"), "{error}");
    }
  });
}

/// The channel can stay open after the end.
#[test]
fn a_signal_for_a_program_that_ended_goes_to_nobody() {
  run(async {
    let server = password_server();
    let session = session(&server).await;
    let child = spawn(&session, "exit 3; hang").await;
    assert_eq!(child.status().await, Ok(code(3)));
    child.signal("SIGTERM").expect("a signal");
    child.signal("SIGNOPE").expect_err("no signal of SSH");
    answers(&session).await;
    assert_eq!(server.record().signals, [""; 0]);
  });
}

// ---- What a program starts with ------------------------------------------------------------

#[test]
fn a_program_gets_its_variables_or_does_not_run() {
  run(async {
    let server = server_with(|options| options.env = vec!["LANG".into(), "EMPTY".into()]);
    let session = session(&server).await;
    let options = CommandOptions { shell: shell(&[("LANG", "nl_NL"), ("EMPTY", "")], None), ..Default::default() };
    let done = output(&session, "env LANG; env EMPTY; exit 0", options).await.expect("it runs");
    assert_eq!(done.stdout, b"nl_NL\n\n");

    let options = CommandOptions { shell: shell(&[("LANG", "C"), ("TOKEN", "a secret")], None), ..Default::default() };
    let error = spawn_with(&session, "say never", options).await.err().expect("a refusal");
    assert_eq!(error.code, SshErrorCode::Refused);
    assert!(error.message.contains("TOKEN") && !error.message.contains("a secret"), "{error}");
    assert_eq!(server.until(|record| record.closed == 1).await.commands.len(), 1);
    answers(&session).await;
  });
}

#[test]
fn a_program_sees_its_terminal_and_each_new_size() {
  run(async {
    let server = password_server();
    let session = session(&server).await;
    let pty = Pty::new(80, 24, None).expect("a terminal");
    let options = CommandOptions { shell: shell(&[], Some(pty)), ..Default::default() };
    let child = spawn_with(&session, "size; resized; resized; exit 0", options).await.expect("it runs");
    let mut stdout = child.stdout();
    assert_eq!(line(&mut stdout).await, "80x24 xterm-256color");
    child.resize(100, 30).expect("a new size");
    assert_eq!(line(&mut stdout).await, "100x30");
    child.resize(120, 40).expect("a new size");
    assert_eq!(line(&mut stdout).await, "120x40");
    assert!(child.resize(0, 40).is_err());
    assert_eq!(child.status().await, Ok(code(0)));

    // A size from before the program runs is not lost.
    let pty = Pty::new(80, 24, Some("dumb")).expect("a terminal");
    let options = CommandOptions { shell: shell(&[], Some(pty)), ..Default::default() };
    let child = spawn_with(&session, "size; exit 0", options).await.expect("it runs");
    assert_eq!(all(child.stdout()).await, b"80x24 dumb\n");

    let plain = spawn(&session, "hang").await;
    let error = plain.resize(100, 30).expect_err("there is no terminal");
    assert!(error.contains("pty"), "{error}");
  });
}

#[test]
fn a_shell_and_a_subsystem_open_and_end() {
  run(async {
    let server = server_with(|options| options.subsystems = vec![("echo".into(), "cat; exit 0".into())]);
    let session = session(&server).await;
    let child = session.shell(shell(&[], None)).await.expect("a shell");
    let mut stdout = child.stdout();
    assert_eq!(line(&mut stdout).await, "a shell");
    child.write(b"typed\n".to_vec()).await.expect("stdin is open");
    assert_eq!(line(&mut stdout).await, "typed");
    child.close_stdin().await.expect("stdin ends");
    child.close_stdin().await.expect("also twice");
    let error = child.write(b"late".to_vec()).await.expect_err("stdin has ended");
    assert_eq!(error.code, SshErrorCode::Refused);
    assert_eq!(child.status().await, Ok(code(0)));

    let subsystem = |name| session.subsystem(name, UnreadLimits::default()).expect("a name");
    let child = subsystem("echo").await.expect("the subsystem runs");
    child.write(b"data".to_vec()).await.expect("stdin is open");
    child.close_stdin().await.expect("stdin ends");
    assert_eq!(all(child.stdout()).await, b"data");
    let error = subsystem("nothing").await.err().expect("a refusal");
    assert_eq!(error.code, SshErrorCode::Refused);
    assert!(error.message.contains("the subsystem nothing"), "{error}");
    answers(&session).await;
  });
}

#[test]
fn wrong_values_are_refused_before_a_channel_opens() {
  let env = |name: &str, value: &str| {
    ShellOptions::new(vec![(name.into(), value.into())], None, UnreadLimits::default()).err().expect("a wrong variable")
  };
  for name in ["", "A=B", "A\0B"] {
    assert!(env(name, "x").contains("no name"));
  }
  assert!(env("A", "x\0y").contains("env.A"));
  assert!(Pty::new(0, 24, None).is_err());
  assert!(Pty::new(80, 0, None).is_err());
  assert!(Pty::new(80, 24, Some("a\0b")).is_err());
  assert!(UnreadLimits::new(Some(0), None).expect_err("no room").contains("maxUnreadStdout"));
  assert!(UnreadLimits::new(None, Some(0)).expect_err("no room").contains("maxUnreadStderr"));
  run(async {
    let server = password_server();
    let session = session(&server).await;
    assert!(session.command("a\0b", CommandOptions::default()).is_err());
    for name in ["", "a\0b"] {
      assert!(session.subsystem(name, UnreadLimits::default()).is_err());
    }
    assert_eq!(server.record().channels, 0);
  });
}

// ---- A server that does not do it ----------------------------------------------------------------

#[test]
fn a_channel_that_the_server_refuses_says_why() {
  run(async {
    let server = server_with(|options| options.channels_max = 1);
    let session = session(&server).await;
    let child = spawn(&session, "hang").await;
    let error = spawn_with(&session, "say no", CommandOptions::default()).await.err().expect("a refusal");
    assert_eq!(error.code, SshErrorCode::Refused);
    assert!(error.message.contains("refused the command: "), "{error}");
    drop(child);
    server.until(|record| record.closed == 1).await;
    answers(&session).await;
  });
}

#[test]
fn a_channel_that_closes_before_the_program_runs_is_a_refusal() {
  run(async {
    let server = server_with(|options| options.fault = Some(Fault::ClosesAtCommand));
    let session = session(&server).await;
    let error = spawn_with(&session, "say no", CommandOptions::default()).await.err().expect("a refusal");
    assert_eq!(error.code, SshErrorCode::Refused);
    session.russh().send_ping().await.expect("the session goes on");
  });
}

/// A server that never answers an open, a variable or a command.
#[test]
fn a_silent_server_ends_an_open_in_a_timeout() {
  // Long for a machine under load, which opens the channel within it.
  const OPEN_TIMEOUT: Duration = Duration::from_secs(1);
  run(async {
    for (fault, what) in [
      (Fault::SilentAtOpen, "the command"),
      (Fault::SilentAtEnv, "the variable LANG"),
      (Fault::SilentAtCommand, "the command"),
    ] {
      let server = server_with(|options| options.fault = Some(fault));
      let mut options = options(vec![password(PASSWORD)], pins(&server));
      options.open_timeout = OPEN_TIMEOUT;
      let session = passed(result(connect_to(server.address(), options)).await);
      let command = CommandOptions { shell: shell(&[("LANG", "C")], None), ..Default::default() };
      let command = if fault == Fault::SilentAtCommand { CommandOptions::default() } else { command };
      let error = spawn_with(&session, "say no", command).await.err().expect("a timeout");
      assert_eq!(error.code, SshErrorCode::Timeout, "{fault:?}: {error}");
      assert!(error.message.contains(&format!("no answer to {what} in 1000 ms")), "{error}");
      // A channel that is confirmed after the timeout is closed too.
      server.confirm();
      let signals = server.until(|record| record.closed == 1).await.signals;
      // Only the command that was sent can run. It does not end after the
      // first signal, so it gets two.
      let kills = if fault == Fault::SilentAtCommand { 2 } else { 0 };
      assert_eq!(signals, vec!["SIGKILL"; kills], "{fault:?}");
      session.russh().send_ping().await.expect("the session goes on");
    }
  });
}

/// `output` gives up while its program does not run yet.
#[test]
fn an_output_that_is_late_signals_only_a_program_that_it_asked_for() {
  // Long for a machine under load, which gets to the fault within it.
  const TIMEOUT: Duration = Duration::from_secs(1);
  run(async {
    // The last one gets two: it does not end after the first.
    for (fault, kills) in [(Fault::SilentAtOpen, 0), (Fault::SilentAtEnv, 0), (Fault::SilentAtCommand, 2)] {
      let server = server_with(|options| options.fault = Some(fault));
      let session = session(&server).await;
      let env: &[_] = if fault == Fault::SilentAtEnv { &[("LANG", "C")] } else { &[] };
      let options = CommandOptions { shell: shell(env, None), timeout: Some(TIMEOUT), ..Default::default() };
      let error = output(&session, "say no", options).await.expect_err("it takes too long");
      assert!(matches!(error, OutputError::Ssh(error) if error.code == SshErrorCode::Timeout), "{fault:?}");
      server.confirm();
      let signals = server.until(|record| record.closed == 1).await.signals;
      assert_eq!(signals, vec!["SIGKILL"; kills], "{fault:?}");
    }
  });
}

/// The read-ahead of a channel that the server never confirms ends with the
/// timeout, and not with the session.
#[test]
fn an_open_that_timed_out_keeps_no_credit() {
  run(async {
    let server = server_with(|options| options.fault = Some(Fault::SilentAtOpen));
    let mut options = options(vec![password(PASSWORD)], pins(&server));
    options.open_timeout = Duration::from_millis(100);
    let session = passed(result(connect_to(server.address(), options)).await);
    let credit = || session.credit().load(Ordering::Relaxed);
    for _ in 0..3 {
      let error = spawn_with(&session, "say no", CommandOptions::default()).await.err().expect("a timeout");
      assert_eq!(error.code, SshErrorCode::Timeout);
      assert_eq!(credit(), 0);
    }
    server.confirm();
    server.until(|record| record.closed == 3).await;
    while credit() > 0 || session.channels() > 0 {
      tokio::time::sleep(Duration::from_millis(1)).await;
    }
  });
}

#[test]
fn an_open_that_is_dropped_closes_its_channel() {
  run(async {
    let server = server_with(|options| options.fault = Some(Fault::SilentAtOpen));
    let session = session(&server).await;
    let opening = tokio::spawn(session.command("hang", CommandOptions::default()).expect("a command").spawn());
    server.until(|record| record.channels == 1).await;
    opening.abort();
    assert!(opening.await.is_err_and(|error| error.is_cancelled()));
    server.confirm();
    let record = server.until(|record| record.closed == 1).await;
    assert!(record.commands.is_empty(), "the command does not start");
  });
}

// ---- The end of the session ------------------------------------------------------------------------

/// What each part of a child says after the session ended.
async fn assert_lost(child: Child, stdout: ByteStream) {
  let error = child.status().await.expect_err("the exit is not known");
  assert_eq!(error.code, SshErrorCode::Disconnected);
  for stream in [stdout, child.stderr()] {
    let (_, error) = until_error(stream).await;
    assert_eq!(SshError::from_stream(error).code, SshErrorCode::Disconnected);
  }
  let error = child.write(b"more".to_vec()).await.expect_err("nobody takes it");
  assert_eq!(error.code, SshErrorCode::Disconnected);
}

#[test]
fn a_closed_session_ends_its_programs() {
  run(async {
    let server = password_server();
    let session = session(&server).await;
    let child = spawn(&session, "say ready; hang").await;
    let mut stdout = child.stdout();
    assert_eq!(line(&mut stdout).await, "ready");
    let known = spawn(&session, "exit 5").await;
    assert_eq!(known.status().await, Ok(code(5)));
    let command = session.command("say late", CommandOptions::default()).expect("a command");
    session.close();
    assert_lost(child, stdout).await;
    assert_eq!(known.status().await, Ok(code(5)), "what is known stays");
    let error = command.spawn().await.err().expect("no session");
    assert_eq!(error.code, SshErrorCode::Disconnected);
    let Err(OutputError::Ssh(error)) = command.output().await else { panic!("no session") };
    assert_eq!(error.code, SshErrorCode::Disconnected);
  });
}

/// The output that came before the end of the connection is not lost.
#[test]
fn a_held_stdout_outlives_the_connection() {
  run(async {
    let server = password_server();
    let session = session(&server).await;
    let done = spawn(&session, &format!("out {HELD_BYTES}; exit 7")).await;
    assert_eq!(done.status().await, Ok(code(7)));
    let cut = spawn(&session, &format!("out {ENDLESS_BYTES}")).await;
    // The close of the first channel comes before this answer.
    answers(&session).await;
    server.disconnect("Going down");
    session.closed().await.expect("a reason");
    assert_same(&all(done.stdout()).await, &pattern(HELD_BYTES));
    // The tasks end without a reader: russh's loop can wait for them.
    while session.channels() > 0 {
      tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let (held, error) = until_error(cut.stdout()).await;
    assert_same(&held, &pattern(held.len()));
    assert!(SshError::from_stream(error).message.contains("Going down"));
  });
}

/// The channel's queue is full, so russh's loop waits and sees nothing.
#[test]
fn a_flood_on_a_held_channel_does_not_keep_the_session() {
  run(async {
    let server = password_server();
    let session = session(&server).await;
    let idle = spawn(&session, "hang").await;
    let child = spawn(&session, &format!("out {HELD_BYTES}; exit 7; flood")).await;
    assert_eq!(child.status().await, Ok(code(7)));
    // An answer that is only late makes the test weaker, not wrong.
    while tokio::time::timeout(Duration::from_millis(300), session.russh().send_ping()).await.is_ok() {}
    session.close();
    assert_eq!(session.closed().await, None);
    server.until(|record| record.open == 0).await;
    let stdout = idle.stdout();
    assert_lost(idle, stdout).await;
  });
}

/// How much the server can send is what this side can hold. A report of the
/// end has texts of the server's in it, which count for no window.
#[test]
fn a_program_that_ends_twice_ends_the_session() {
  run(async {
    let server = password_server();
    let session = session(&server).await;
    // The client still holds the stdout before the reports.
    let text = 200_000;
    let child = spawn(&session, &format!("out {HELD_BYTES}; dies {text}")).await;
    assert_eq!(child.status().await, Ok(signal("SIGKILL")));
    let error = session.closed().await.expect("a reason");
    assert_eq!(error.code, SshErrorCode::Protocol);
    assert!(error.message.ends_with("reported the end of a program twice"), "{error}");
    let record = server.until(|record| record.open == 0).await;
    // The rest is in the buffers of the two sockets.
    assert!(record.sent < HELD_BYTES + 32 * MIB, "{}", record.sent);
    let (held, _) = until_error(child.stdout()).await;
    assert_same(&held, &pattern(HELD_BYTES));
    assert_eq!(child.status().await, Ok(signal("SIGKILL")), "the first report stays");
  });
}

/// The reports can come before the task of the channel knows that it is
/// open. The queue is there already.
#[test]
fn a_channel_that_ends_twice_as_it_opens_ends_the_session() {
  run(async {
    let server = server_with(|options| options.fault = Some(Fault::EndsTwiceAtOpen));
    let session = session(&server).await;
    let _ = spawn_with(&session, "hang", CommandOptions::default()).await;
    assert_eq!(session.closed().await.expect("a reason").code, SshErrorCode::Protocol);
  });
}

/// The bound holds for a channel that `Channels` does not know, and a report
/// for each channel is right.
#[test]
fn each_channel_ends_once() {
  let id = channel_id;
  let channels = Channels::default();
  channels.exit_status(id(1), 0).expect("the first one");
  channels.exit_signal(id(2), &Sig::TERM).expect("the first one of another channel");
  channels.exit_status(id(1), 0).expect_err("the second one");
  channels.exit_signal(id(2), &Sig::TERM).expect_err("the second one");
  channels.closed(id(1));
  channels.exit_status(id(1), 0).expect("nothing is kept of a channel that closed");
}

#[test]
fn a_link_that_drops_ends_the_programs() {
  run(async {
    let server = server_with(|options| options.window = 16 * MIB as u32);
    // Enough for a server under load to answer before the link drops.
    let keep_alive = KeepAlive::new(Duration::from_secs(4), 1).expect("a keepalive");
    let drops = async |writes: bool| {
      let (session, relay) = relayed(&server, Some(keep_alive)).await;
      let child = spawn(&session, "say ready; hang").await;
      let mut stdout = child.stdout();
      assert_eq!(line(&mut stdout).await, "ready");
      relay.drop_link();
      let started = Instant::now();
      let write = writes.then(|| tokio::spawn(child.write(many(4 * MIB))));
      assert_lost(child, stdout).await;
      assert!(started.elapsed() < keep_alive.bound() + SLACK, "{:?}", started.elapsed());
      if let Some(write) = write {
        // All of it can be in russh's own queue.
        let _ = write.await.expect("the write ends");
      }
      session.closed().await.expect("a reason");
      relay.near_closes().await;
    };
    tokio::join!(drops(false), drops(true));
  });
}

#[test]
fn a_program_ends_with_its_last_handle_and_keeps_the_session_until_then() {
  run(async {
    let server = password_server();
    let one = session(&server).await;
    // The child itself is dropped at once: a stream holds the channel, and
    // so does a status that nobody has yet.
    let mut stdout = spawn(&one, &format!("out {}; exit 0", 4 * MIB)).await.stdout();
    let child = spawn(&one, "signalled; exit 6").await;
    drop(spawn(&one, "hang").await);
    server.until(|record| record.closed == 1).await;
    child.signal("SIGINT").expect("a signal");
    let status = child.status();
    drop(child);
    let closed = one.closed();
    drop(one);
    assert_eq!(status.await, Ok(code(6)));
    let mut count = 0;
    while let Some(part) = next(&mut stdout).await {
      count += part.expect("data").len();
    }
    assert_eq!(count, 4 * MIB);
    assert_eq!(server.record().open, 1);
    drop(stdout);
    assert_eq!(closed.await, None);
    server.until(|record| record.open == 0).await;
  });
}

/// A program that dies of its kill and the close of the client can cross.
#[test]
fn the_test_server_counts_a_channel_that_closed_once() {
  run(async {
    let server = password_server();
    let session = session_killing(&server, Duration::ZERO, Duration::ZERO).await;
    for _ in 0..RACE_ROUNDS {
      spawn(&session, "hang").await.kill();
    }
    server.until(|record| record.closed >= RACE_ROUNDS).await;
    while session.channels() > 0 {
      tokio::time::sleep(Duration::from_millis(1)).await;
    }
    session.close();
    assert_eq!(server.until(|record| record.open == 0).await.closed, RACE_ROUNDS);
  });
}

/// The server of these tests has to last for a long one: a program that ended
/// takes no place, whoever closed its channel, and neither does a session.
#[test]
fn the_test_server_keeps_nothing_of_what_ended() {
  // Places for channels at the server, and more programs than that.
  const PLACES: usize = 2;
  const PROGRAMS: usize = 2 * PLACES + 1;
  run(async {
    let server = server_with(|options| options.channels_max = PLACES);
    let session = session(&server).await;
    for _ in 0..PROGRAMS {
      assert_eq!(output(&session, "exit 3", CommandOptions::default()).await.expect("there is room").exit, code(3));
      let child = spawn(&session, "hang").await;
      child.kill();
      while session.channels() > 0 {
        tokio::time::sleep(Duration::from_millis(1)).await;
      }
    }
    assert_eq!(server.handles(), 1);
    session.close();
    server.until(|record| record.open == 0).await;
    assert_eq!(server.handles(), 0);

    let server = server_with(|options| {
      options.channels_max = 1;
      options.fault = Some(Fault::ClosesAtCommand);
    });
    let session = self::session(&server).await;
    for _ in 0..PROGRAMS {
      let error = spawn_with(&session, "say no", CommandOptions::default()).await.err().expect("a refusal");
      assert!(error.message.contains("closed the channel"), "{error}");
    }
  });
}
