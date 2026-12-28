use std::sync::Arc;

use crate::discovery::routes::{Route, Routes, MAX_EARLY, ROUTE_QUEUE};

const DAEMON: &str = ":1.0";
const STRANGER: &str = ":1.9";
const PATH: &str = "/Client1/ServiceResolver1";
const OTHER_PATH: &str = "/Client1/ServiceResolver2";

/// What the route has now: its signals, and "end" when it ended.
fn read(route: &mut Route<usize>) -> Vec<String> {
  let runtime = tokio::runtime::Builder::new_current_thread().build().expect("a runtime");
  runtime.block_on(async {
    let mut lines = Vec::new();
    loop {
      tokio::select! {
        biased;
        signal = route.next() => match signal {
          Some(signal) => lines.push(signal.to_string()),
          None => {
            lines.push("end".to_string());
            return lines;
          }
        },
        () = std::future::ready(()) => return lines,
      }
    }
  })
}

fn routes() -> Arc<Routes<usize>> {
  Routes::new()
}

#[test]
fn a_signal_before_the_claim_is_kept_and_comes_first() {
  let routes = routes();
  let making = routes.making(DAEMON);
  routes.deliver(DAEMON, PATH, 1);
  routes.deliver(DAEMON, OTHER_PATH, 2);
  let mut route = making.claim(PATH);
  routes.deliver(DAEMON, PATH, 3);
  assert_eq!(read(&mut route), ["1", "3"]);
}

#[test]
fn a_claim_leaves_the_early_signals_of_the_others_being_made() {
  let routes = routes();
  let (one, two) = (routes.making(DAEMON), routes.making(DAEMON));
  routes.deliver(DAEMON, PATH, 1);
  routes.deliver(DAEMON, OTHER_PATH, 2);
  let mut first = one.claim(PATH);
  let mut second = two.claim(OTHER_PATH);
  assert_eq!(read(&mut first), ["1"]);
  assert_eq!(read(&mut second), ["2"]);
}

#[test]
fn nothing_is_kept_while_nothing_is_being_made() {
  let routes = routes();
  routes.deliver(DAEMON, PATH, 1);
  assert_eq!(read(&mut routes.making(DAEMON).claim(PATH)), Vec::<String>::new());
}

#[test]
fn what_was_kept_goes_with_the_last_one_being_made() {
  let routes = routes();
  let given_up = routes.making(DAEMON);
  routes.deliver(DAEMON, PATH, 1);
  drop(given_up);
  assert_eq!(read(&mut routes.making(DAEMON).claim(PATH)), Vec::<String>::new());
}

#[test]
fn a_dropped_route_is_closed() {
  let routes = routes();
  drop(routes.making(DAEMON).claim(PATH));
  // Kept as of an unknown path, not sent to the route that is gone.
  let making = routes.making(DAEMON);
  routes.deliver(DAEMON, PATH, 1);
  assert_eq!(read(&mut making.claim(PATH)), ["1"]);
}

#[test]
fn another_sender_takes_no_room_and_the_room_has_an_end() {
  let routes = routes();
  let (one, two) = (routes.making(DAEMON), routes.making(DAEMON));
  (0..MAX_EARLY).for_each(|n| routes.deliver(STRANGER, &format!("/{n}"), n));
  (0..MAX_EARLY + 1).for_each(|n| routes.deliver(DAEMON, &format!("/{n}"), n));
  let last = MAX_EARLY - 1;
  assert_eq!(read(&mut one.claim(&format!("/{last}"))), [last.to_string()]);
  assert_eq!(read(&mut two.claim(&format!("/{MAX_EARLY}"))), Vec::<String>::new());
}

#[test]
fn a_path_of_another_daemon_is_another_route() {
  let routes = routes();
  let mut route = routes.making(DAEMON).claim(PATH);
  routes.deliver(STRANGER, PATH, 1);
  assert_eq!(read(&mut route), Vec::<String>::new());
}

#[test]
fn a_route_that_falls_behind_ends_after_what_fitted() {
  let fitted: Vec<String> = (0..ROUTE_QUEUE).map(|n| n.to_string()).chain(["end".to_string()]).collect();
  let routes = routes();
  let mut route = routes.making(DAEMON).claim(PATH);
  (0..ROUTE_QUEUE + 2).for_each(|n| routes.deliver(DAEMON, PATH, n));
  assert_eq!(read(&mut route), fitted);
  // The same for signals that came before the claim.
  let making = routes.making(DAEMON);
  (0..ROUTE_QUEUE + 2).for_each(|n| routes.deliver(DAEMON, OTHER_PATH, n));
  assert_eq!(read(&mut making.claim(OTHER_PATH)), fitted);
}
