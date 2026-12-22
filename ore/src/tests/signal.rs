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
