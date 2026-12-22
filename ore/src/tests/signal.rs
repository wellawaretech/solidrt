use crate::signal::SignalStream;

/// A current-thread runtime with the IO driver tokio's signals need.
fn runtime() -> tokio::runtime::Runtime {
  tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime")
}

#[test]
fn an_unknown_signal_is_refused() {
  let refused = SignalStream::open("SIGNOPE").err().expect("refused");
  assert!(refused.contains("unrecognized signal"), "{refused}");
  let refused = crate::signal::ignored_at_start("SIGNOPE").expect_err("refused");
  assert!(refused.contains("unrecognized signal"), "{refused}");
}

// Windows has no inherited ignore one can read: it says so.
#[cfg(windows)]
#[test]
fn windows_cannot_say_what_was_ignored_at_start() {
  assert_eq!(crate::signal::ignored_at_start("SIGINT"), Ok(None));
}

// The default action comes back with the last stream: the count of open
// streams is what the action reads. SIGUSR2 is no other test's.
#[cfg(unix)]
#[test]
fn the_open_streams_of_a_signal_are_counted_until_dropped() {
  use crate::signal::open_streams;
  let before = open_streams(libc::SIGUSR2);
  runtime().block_on(async {
    let first = SignalStream::open("SIGUSR2").expect("opens");
    let second = SignalStream::open("SIGUSR2").expect("opens again");
    assert_eq!(open_streams(libc::SIGUSR2), before + 2);
    drop(first);
    assert_eq!(open_streams(libc::SIGUSR2), before + 1);
    drop(second);
    assert_eq!(open_streams(libc::SIGUSR2), before);
  });
}

// Windows has one signal, SIGINT (Ctrl+C); SIGTERM does not exist there.
#[cfg(windows)]
#[test]
fn windows_opens_sigint_and_refuses_sigterm() {
  runtime().block_on(async {
    assert!(SignalStream::open("SIGINT").is_ok());
    let refused = SignalStream::open("SIGTERM").err().expect("refused");
    assert!(refused.contains("unsupported signal"), "{refused}");
  });
}

// `send` takes Node's signal names and refuses any other.
#[test]
fn a_sendable_signal_is_parsed_by_its_name() {
  use crate::signal::Sendable;
  assert_eq!(Sendable::parse("SIGKILL").expect("sendable").name(), "SIGKILL");
  let refused = Sendable::parse("SIGNOPE").expect_err("refused");
  assert!(refused.contains("unknown signal"), "{refused}");
  assert!(Sendable::parse("sigkill").is_err(), "names are exact");
}

// Every signal between processes on Windows ends the process, so only the
// three that end it are taken there.
#[cfg(windows)]
#[test]
fn windows_sends_only_the_signals_that_end_a_process() {
  use crate::signal::Sendable;
  assert!(Sendable::parse("SIGTERM").is_ok());
  let refused = Sendable::parse("SIGSTOP").expect_err("refused");
  assert!(refused.contains("cannot be sent on Windows"), "{refused}");
}

// A pid no process has takes no signal, and pid 0 (this process group on
// unix) is never signalled.
#[cfg(unix)]
#[test]
fn a_signal_to_no_process_is_not_taken() {
  use crate::signal::{send, Sendable};
  let cont = Sendable::parse("SIGCONT").expect("sendable");
  assert!(!send(u32::MAX, cont));
  assert!(!send(0, cont));
}
