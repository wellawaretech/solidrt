//! A signal's default action comes back with its last stream (unix). A
//! signal ends the process under test, so each case runs this test binary
//! again as a helper process (`helper`, picked by `HELPER_ROLE`), signals
//! it, and reads how it ended.
#![cfg(unix)]

use std::io::{BufRead, BufReader};
use std::os::unix::process::ExitStatusExt;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use ore::signal::SignalStream;

/// The environment variable that makes `helper` play a role; unset, it
/// does nothing (the normal test run).
const HELPER_ROLE: &str = "ORE_SIGNAL_TEST_HELPER";

/// The line a helper prints once its streams are as its role says.
const READY: &str = "helper ready";

/// How long a helper waits for the signal, and the test for the helper's
/// end: far past what a delivery on one machine takes.
const WAIT: Duration = Duration::from_secs(10);

/// How often the test looks whether the helper ended.
const POLL: Duration = Duration::from_millis(10);

/// The line a `hangup` helper prints before its reading of SIGHUP.
const HANGUP_IGNORED: &str = "SIGHUP ignored at start: ";

/// A helper's exit code when no signal came within `WAIT`.
const NO_SIGNAL: i32 = 2;

/// Run as a helper when `HELPER_ROLE` is set: `dropped` opens a SIGTERM
/// stream and drops it, `kept` keeps one, `reopened` drops one and opens
/// another. Then it says it is ready and waits for SIGTERM: a kept stream
/// receives it (exit 0), with none open the default action ends the
/// process.
#[test]
fn helper() {
  let Ok(role) = std::env::var(HELPER_ROLE) else {
    return;
  };
  let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime");
  runtime.block_on(async {
    let mut kept = match role.as_str() {
      "dropped" => {
        drop(SignalStream::open("SIGTERM").expect("opens"));
        None
      }
      "kept" => Some(SignalStream::open("SIGTERM").expect("opens")),
      "reopened" => {
        drop(SignalStream::open("SIGTERM").expect("opens"));
        Some(SignalStream::open("SIGTERM").expect("opens again"))
      }
      "hangup" => {
        // A stream changes the disposition; the start's reading stays.
        drop(SignalStream::open("SIGHUP").expect("opens"));
        let ignored = ore::signal::ignored_at_start("SIGHUP").expect("a known signal");
        println!("{HANGUP_IGNORED}{ignored:?}");
        std::process::exit(0);
      }
      other => panic!("no helper role {other}"),
    };
    println!("{READY}");
    match kept.as_mut() {
      Some(stream) => match tokio::time::timeout(WAIT, stream.recv()).await {
        Ok(true) => std::process::exit(0),
        _ => std::process::exit(NO_SIGNAL),
      },
      None => {
        tokio::time::sleep(WAIT).await;
        std::process::exit(NO_SIGNAL);
      }
    }
  });
}

/// Start this binary as a helper in `role`, and wait until it is ready.
fn start(role: &str) -> Child {
  let exe = std::env::current_exe().expect("the test binary");
  let mut child = Command::new(exe)
    .args(["--exact", "helper", "--nocapture", "--test-threads=1"])
    .env(HELPER_ROLE, role)
    .stdout(Stdio::piped())
    .spawn()
    .expect("the helper starts");
  let stdout = child.stdout.take().expect("piped stdout");
  for line in BufReader::new(stdout).lines() {
    // The test harness may print the test's name on the same line first.
    if line.expect("a line").trim_end().ends_with(READY) {
      return child;
    }
  }
  let _ = child.kill();
  let status = child.wait().expect("the helper's end");
  panic!("the helper ended before it was ready: {status}");
}

/// Send SIGTERM to `child` and wait for its end within `WAIT`.
fn terminate(mut child: Child) -> std::process::ExitStatus {
  let pid = libc::pid_t::try_from(child.id()).expect("a pid");
  // SAFETY: kill takes no pointer; the pid is our own child, not yet reaped.
  assert_eq!(unsafe { libc::kill(pid, libc::SIGTERM) }, 0, "the signal is sent");
  let deadline = Instant::now() + WAIT;
  loop {
    if let Some(status) = child.try_wait().expect("the helper's state") {
      return status;
    }
    if Instant::now() > deadline {
      let _ = child.kill();
      let _ = child.wait();
      panic!("the helper did not end within {WAIT:?}");
    }
    std::thread::sleep(POLL);
  }
}

#[test]
fn with_its_stream_dropped_sigterm_ends_the_process() {
  let status = terminate(start("dropped"));
  assert_eq!(status.signal(), Some(libc::SIGTERM), "{status}");
}

#[test]
fn a_kept_stream_receives_sigterm() {
  let status = terminate(start("kept"));
  assert_eq!(status.code(), Some(0), "{status}");
}

#[test]
fn a_stream_opened_again_receives_sigterm() {
  let status = terminate(start("reopened"));
  assert_eq!(status.code(), Some(0), "{status}");
}

/// The `hangup` helper's reading, started with SIGHUP ignored (through a
/// shell's `trap "" HUP`, as `nohup` does) or not.
fn hangup_reading(ignored: bool) -> String {
  let exe = std::env::current_exe().expect("the test binary");
  let exe = exe.to_str().expect("a UTF-8 path");
  let trap = if ignored { "trap '' HUP; " } else { "" };
  let output = Command::new("sh")
    .args(["-c", &format!("{trap}exec \"$0\" --exact helper --nocapture --test-threads=1"), exe])
    .env(HELPER_ROLE, "hangup")
    .output()
    .expect("the helper runs");
  let printed = String::from_utf8_lossy(&output.stdout);
  let line = printed.lines().find_map(|line| line.split_once(HANGUP_IGNORED)).map(|(_, reading)| reading.trim());
  line.expect("the helper's reading").to_string()
}

#[test]
fn a_signal_ignored_at_start_is_read_as_such_and_stays_read() {
  assert_eq!(hangup_reading(true), "Some(true)");
  assert_eq!(hangup_reading(false), "Some(false)");
}
