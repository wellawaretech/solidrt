//! The end of a channel as a value, without a server.

use std::future::Future;
use std::pin::pin;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll, Wake, Waker};
use std::time::Duration;

use tokio::time::Instant;

use super::channel::{channel_id, code, FOREVER};
use super::run_paused;
use crate::ssh::channel::state::{ChannelEnd, KILL_AGAIN_DIVISOR};
use crate::ssh::channel::{ChannelState, Channels, Plan, Start};
use crate::ssh::{Exit, ShellOptions};

const KILL: &str = "SIGKILL";

type Step = fn(&ChannelEnd);

const KILLS: Step = ChannelEnd::kill;
const LETS_GO: Step = ChannelEnd::let_go;
const REPORTS: Step = |end| end.report(code(3));

/// The first of the three that gives an exit wins, and a kill counts for as
/// long as the server reported no end.
#[test]
fn a_kill_a_report_and_a_close_come_in_any_order() {
  let orders: [([Step; 3], Exit, bool); 6] = [
    ([KILLS, REPORTS, LETS_GO], Exit::default(), true),
    ([KILLS, LETS_GO, REPORTS], Exit::default(), true),
    ([LETS_GO, KILLS, REPORTS], Exit::default(), true),
    ([LETS_GO, REPORTS, KILLS], Exit::default(), false),
    ([REPORTS, KILLS, LETS_GO], code(3), false),
    ([REPORTS, LETS_GO, KILLS], code(3), false),
  ];
  run_paused(async {
    for (at, (steps, exit, killed)) in orders.into_iter().enumerate() {
      let end = ChannelEnd::default();
      for step in steps {
        step(&end);
      }
      assert_eq!(end.exit().await, exit, "order {at}");
      end.reported().await;
      assert_eq!(end.killed_at().is_some(), killed, "order {at}");
      assert!(end.signals().is_empty(), "order {at}: the program ended");
    }
  });
}

/// Every handle can be gone before the kill, as after a start that took too
/// long. Only the server's own word says that a program ended.
#[test]
fn a_kill_asks_for_the_signal_until_the_server_reported_the_end() {
  let end = ChannelEnd::default();
  end.let_go();
  end.kill();
  end.kill();
  assert_eq!(end.signals(), [KILL]);
  end.sent(KILL);
  end.kill();
  assert!(end.signals().is_empty(), "one kill asks once");
}

#[test]
fn the_kill_waits_behind_the_signals_before_it() {
  let end = ChannelEnd::default();
  for name in ["SIGTERM", "SIGHUP", "SIGTERM"] {
    end.signal(name);
  }
  end.kill();
  assert_eq!(end.signals(), ["SIGTERM", "SIGHUP", KILL]);
  assert_eq!(end.next_signal(), Some("SIGTERM"));
  end.sent("SIGTERM");
}

/// The number of the process can be another's by then.
#[test]
fn no_signal_waits_for_a_program_that_ended() {
  let end = ChannelEnd::default();
  end.signal("SIGTERM");
  end.kill();
  end.report(code(0));
  assert!(end.signals().is_empty(), "the ones from before");
  end.signal("SIGTERM");
  end.signal(KILL);
  assert!(end.signals().is_empty(), "and the ones after it");
}

/// What a waiter finds in the moment that it is woken: nobody can come
/// sooner.
struct Seen {
  end: Arc<ChannelEnd>,
  seen: Mutex<Vec<(bool, Vec<&'static str>)>>,
}

impl Wake for Seen {
  fn wake(self: Arc<Seen>) {
    let now = (self.end.killed_at().is_some(), self.end.signals());
    self.seen.lock().unwrap_or_else(PoisonError::into_inner).push(now);
  }
}

/// What the waiters of `wait` find when `step` wakes them.
fn seen_by<F: Future>(end: &Arc<ChannelEnd>, wait: F, step: Step) -> Vec<(bool, Vec<&'static str>)> {
  let seen = Arc::new(Seen { end: end.clone(), seen: Mutex::default() });
  let waker = Waker::from(seen.clone());
  let mut wait = pin!(wait);
  assert!(wait.as_mut().poll(&mut Context::from_waker(&waker)).is_pending());
  step(end);
  assert!(matches!(wait.as_mut().poll(&mut Context::from_waker(&waker)), Poll::Ready(_)));
  let seen = seen.seen.lock().unwrap_or_else(PoisonError::into_inner);
  seen.clone()
}

/// The next program waits for the ones that were killed. So the exit of a
/// killed program must not show before the kill does.
#[test]
fn nobody_sees_half_of_a_kill_or_of_a_report() {
  let end = Arc::new(ChannelEnd::default());
  assert_eq!(seen_by(&end, end.exit(), KILLS), [(true, vec![KILL])]);
  assert_eq!(seen_by(&end, end.reported(), REPORTS), [(true, vec![])]);
  // Whoever sends the signals hears of a kill that comes after the close.
  let closed = Arc::new(ChannelEnd::default());
  closed.let_go();
  let mut changes = closed.changes();
  assert_eq!(seen_by(&closed, changes.next(), KILLS), [(true, vec![KILL])]);
}

/// The time that a killed program gets, by when the server reports its end.
#[test]
fn the_wait_for_a_killed_program_ends_with_its_report_or_its_time() {
  const WAIT: Duration = Duration::from_secs(10);
  const AGAIN: Duration = Duration::from_secs(10 / KILL_AGAIN_DIVISOR as u64);
  const MOMENT: Duration = Duration::from_millis(1);
  // The report, the end of the wait, and whether the second signal went out.
  let cases = [
    (Duration::ZERO, Duration::ZERO, false),
    (AGAIN - MOMENT, AGAIN - MOMENT, false),
    (AGAIN + MOMENT, AGAIN + MOMENT, true),
    (WAIT - MOMENT, WAIT - MOMENT, true),
    (FOREVER, WAIT, true),
  ];
  for (report, over, signalled) in cases {
    run_paused(async {
      let end = ChannelEnd::default();
      end.kill();
      let killed = end.killed_at().expect("a kill");
      let mut again = None;
      let wait = end.reported_within(killed, WAIT, async { again = Some(killed.elapsed()) });
      let server = async {
        tokio::time::sleep(report).await;
        end.report(code(0));
        std::future::pending::<()>().await
      };
      tokio::select! {
        () = wait => {}
        () = server => {}
      }
      assert_eq!(killed.elapsed(), over, "a report after {report:?}");
      assert_eq!(again, signalled.then_some(AGAIN), "a report after {report:?}");
    });
  }
}

/// A killed program of a server that was asked to run it.
fn killed(channels: &Channels, id: u32) -> Arc<ChannelState> {
  let state = Arc::new(ChannelState::new(&Plan::new(Start::Command("hang".into()), ShellOptions::default())));
  state.asked.store(true, Ordering::Relaxed);
  channels.add(channel_id(id), state.clone());
  state.kill();
  state
}

/// Not even for the moment that a timer takes, which has whole milliseconds.
#[test]
fn a_wait_of_zero_is_no_wait() {
  run_paused(async {
    tokio::time::advance(Duration::from_micros(500)).await;
    let channels = Channels::default();
    killed(&channels, 1);
    let wait = pin!(channels.killed_are_gone(Duration::ZERO)).poll(&mut Context::from_waker(Waker::noop()));
    assert!(wait.is_ready());
  });
}

/// OpenSSH frees the place of a program some time after it reported the end,
/// so the report alone starts nobody.
#[test]
fn the_next_program_waits_until_the_killed_one_is_gone() {
  const WAIT: Duration = Duration::from_secs(10);
  /// The report and the end of the channel come at one and two of it.
  const STEP: Duration = Duration::from_secs(1);
  run_paused(async {
    let channels = Channels::default();
    let started = Instant::now();
    let state = killed(&channels, 1);
    let server = async {
      tokio::time::sleep(STEP).await;
      state.end.report(code(0));
      tokio::time::sleep(STEP).await;
      state.gone.cancel();
    };
    tokio::join!(channels.killed_are_gone(WAIT), server);
    assert_eq!(started.elapsed(), 2 * STEP);
  });
  run_paused(async {
    let channels = Channels::default();
    let started = Instant::now();
    let state = killed(&channels, 1);
    tokio::time::sleep(STEP).await;
    channels.killed_are_gone(WAIT).await;
    assert_eq!(started.elapsed(), WAIT, "from the kill, and no longer");
    // Not a program that ended before its kill, or that nobody killed.
    state.gone.cancel();
    let ended = Arc::new(ChannelState::new(&Plan::new(Start::Shell, ShellOptions::default())));
    ended.asked.store(true, Ordering::Relaxed);
    channels.add(channel_id(2), ended.clone());
    channels.killed_are_gone(FOREVER).await;
    ended.end.report(code(0));
    ended.kill();
    channels.killed_are_gone(FOREVER).await;
    assert_eq!(started.elapsed(), WAIT);
  });
}
