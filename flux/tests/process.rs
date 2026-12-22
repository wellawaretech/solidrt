#![cfg(feature = "compile")]

mod common;

use common::run_source;
use std::time::Duration;

// The liveness and signal tests of flux:process are flux/tests/process.test.ts,
// run by sol test. What stays here is what a test inside the engine cannot
// observe: the engine going idle, a variable the test set in its own
// environment, and the process ending.

// A signal listener holds the engine loop open; unsubscribing the last one
// must let it go idle right away, not on the next delivery of the signal.
#[tokio::test]
async fn signal_unsubscribe_lets_engine_idle() {
  let run = run_source(
    r#"
      import { on, pid } from "flux:process"
      console.log("pid", typeof pid, pid > 0)
      let off = on("SIGUSR1", () => {})
      setTimeout(() => { off(); console.log("off") }, 50)
    "#,
  );
  let out = tokio::time::timeout(Duration::from_secs(5), run)
    .await
    .expect("engine stayed alive after the last signal listener was removed");
  assert!(out.errors().is_empty(), "stderr: {}", out.errors());
  assert_eq!(out.lines_at(flux::LogLevel::Log), vec!["pid number true", "off"]);
}

#[tokio::test]
async fn env_is_a_snapshot_of_the_environment() {
  std::env::set_var("FLUX_TEST_ENV", "yes");
  let out = run_source(
    r#"
      import { env } from "flux:process"
      console.log(env.FLUX_TEST_ENV, env.FLUX_TEST_UNSET === undefined)
    "#,
  )
  .await;
  assert!(out.errors().is_empty(), "stderr: {}", out.errors());
  assert_eq!(out.log(), "yes true");
}

// exit ends the process inside the call, so these run the flux binary on a
// script from stdin and read its status and output.
fn run_flux(source: &str) -> std::process::Output {
  use std::io::Write;
  use std::process::{Command, Stdio};
  let mut child = Command::new(env!("CARGO_BIN_EXE_flux"))
    .arg("-")
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()
    .expect("start the flux binary");
  child.stdin.take().expect("stdin is piped").write_all(source.as_bytes()).expect("write the script");
  child.wait_with_output().expect("wait for the flux binary")
}

#[test]
fn exit_ends_the_process_with_the_code() {
  let out = run_flux(
    r#"
      import { exit } from "flux:process"
      setTimeout(() => console.log("never"), 0)
      console.log("before")
      exit(3)
      console.log("after")
    "#,
  );
  assert_eq!(out.status.code(), Some(3));
  assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "before");
}

// The binary prints "log" and "debug" on stdout, "warn" and "error" on
// stderr, as Node, Deno and Bun do: a trace too, which every host files at
// "log" (the binary goes by its kind), and an uncaught error.
#[test]
fn warnings_and_errors_print_on_stderr() {
  let out = run_flux(
    r#"
      console.log("log"); console.info("info"); console.debug("debug")
      console.warn("warn"); console.error("error"); console.assert(false, "assert")
      console.trace("trace")
      throw new Error("uncaught")
    "#,
  );
  assert_eq!(out.status.code(), Some(1));
  let stdout = String::from_utf8_lossy(&out.stdout);
  assert_eq!(stdout.lines().collect::<Vec<_>>(), vec!["log", "info", "debug"]);
  let stderr = String::from_utf8_lossy(&out.stderr);
  let lines: Vec<&str> = stderr.lines().collect();
  assert_eq!(lines[..4], ["warn", "error", "Assertion failed: assert", "Trace: trace"]);
  assert!(stderr.contains("uncaught"), "stderr: {stderr}");
}

#[test]
fn exit_defaults_to_success() {
  let out = run_flux(
    r#"
      import { exit } from "flux:process"
      exit()
    "#,
  );
  assert_eq!(out.status.code(), Some(0));
}

#[test]
fn exit_refuses_a_code_no_os_carries() {
  let out = run_flux(
    r#"
      import { exit } from "flux:process"
      for (let code of [256, -1, 1.5]) {
        try { exit(code) } catch (e) { console.log(e.message) }
      }
    "#,
  );
  let printed = String::from_utf8_lossy(&out.stdout);
  let lines: Vec<&str> = printed.lines().collect();
  assert_eq!(
    lines,
    vec![
      "exit: code 256 is not an integer in 0..255",
      "exit: code -1 is not an integer in 0..255",
      "exit: code 1.5 is not an integer in 0..255",
    ]
  );
  assert_eq!(out.status.code(), Some(0));
}

// Without the host's say (run_source sets no ProcessExit, like a windowed
// app's engine and like an isolate) exit throws and the process goes on.
#[tokio::test]
async fn exit_throws_where_the_host_did_not_allow_it() {
  let out = run_source(
    r#"
      import { exit } from "flux:process"
      try { exit(0) } catch (e) { console.log(e.message.startsWith("exit: this host does not end through flux:process")) }
      console.log("still here")
    "#,
  )
  .await;
  assert!(out.errors().is_empty(), "stderr: {}", out.errors());
  assert_eq!(out.lines_at(flux::LogLevel::Log), vec!["true", "still here"]);
}

// Once the last listener of a signal is removed, the signal gets its default
// action: SIGTERM ends the process. The
// script subscribes, unsubscribes and then waits on a timer it would
// outlive the test with; the test signals it once it says so.
#[cfg(unix)]
#[test]
fn a_signal_without_listeners_takes_its_default_action() {
  use std::io::{BufRead, BufReader, Write};
  use std::os::unix::process::ExitStatusExt;
  use std::process::{Command, Stdio};
  /// How long the test waits for the script, and the script on its timer.
  const WAIT: Duration = Duration::from_secs(10);
  /// How often the test looks whether the script ended.
  const POLL: Duration = Duration::from_millis(10);
  /// How long the script waits after the unsubscribe before it says it is
  /// ready: a turn, for the watcher to let the signal go.
  const SETTLE_MS: u64 = 50;
  let mut child = Command::new(env!("CARGO_BIN_EXE_flux"))
    .arg("-")
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .spawn()
    .expect("start the flux binary");
  let script = format!(
    r#"
    import {{ on }} from "flux:process"
    let off = on("SIGTERM", () => console.log("caught"))
    setTimeout(() => {{
      off()
      // A turn later the watcher has let the signal go.
      setTimeout(() => console.log("ready"), {SETTLE_MS})
    }})
    setTimeout(() => console.log("survived"), {wait})
  "#,
    wait = WAIT.as_millis()
  );
  child.stdin.take().expect("stdin is piped").write_all(script.as_bytes()).expect("write the script");
  let stdout = child.stdout.take().expect("stdout is piped");
  let mut lines = BufReader::new(stdout).lines();
  assert_eq!(lines.next().map(|line| line.expect("a line")).as_deref(), Some("ready"));
  let pid = libc::pid_t::try_from(child.id()).expect("a pid");
  // SAFETY: kill takes no pointer; the pid is our own child, not yet reaped.
  assert_eq!(unsafe { libc::kill(pid, libc::SIGTERM) }, 0);
  let deadline = std::time::Instant::now() + WAIT;
  let status = loop {
    if let Some(status) = child.try_wait().expect("the child's state") {
      break status;
    }
    if std::time::Instant::now() > deadline {
      let _ = child.kill();
      panic!("the script outlived SIGTERM");
    }
    std::thread::sleep(POLL);
  };
  assert_eq!(status.signal(), Some(libc::SIGTERM), "{status}");
  assert_eq!(lines.next().map(|line| line.expect("a line")), None, "nothing caught it");
}
