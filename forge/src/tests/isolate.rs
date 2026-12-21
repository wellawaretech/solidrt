// forge::isolate::Link: the port link semantics the flux Port class marshals.

use crate::isolate::{
  CallError, Kill, Link, Msg, MAX_ERROR_MESSAGE_BYTES, MAX_ERROR_NAME_BYTES, MAX_ERROR_STACK_BYTES,
};
use crate::Value;

fn call(id: u64) -> Msg {
  Msg::Call { id, name: "f".into(), args: Vec::new() }
}

#[tokio::test]
async fn link_pair_delivers_in_order_and_closes() {
  let (a, b) = Link::pair();
  a.send(call(1)).expect("send 1");
  a.send(call(2)).expect("send 2");
  a.close();
  assert!(matches!(b.recv().await, Some(Msg::Call { id: 1, .. })));
  assert!(matches!(b.recv().await, Some(Msg::Call { id: 2, .. })));
  assert!(matches!(b.recv().await, None));
  assert!(matches!(b.recv().await, None), "closed stays closed");
  assert!(a.send(call(3)).is_err(), "sending on a closed end fails");
  // The other direction is independent of a's close.
  b.send(Msg::Reply { id: 1, result: Ok(Value::Null) }).expect("send reply");
  b.send(Msg::Error("boom".into())).expect("send error");
  assert!(matches!(a.recv().await, Some(Msg::Reply { id: 1, result: Ok(Value::Null) })));
  assert!(matches!(a.recv().await, Some(Msg::Error(e)) if e == "boom"));
}

#[tokio::test]
async fn send_to_a_dropped_peer_is_silent() {
  let (a, b) = Link::pair();
  drop(b);
  assert!(a.send(call(1)).is_ok());
  assert!(matches!(a.recv().await, None));
}

#[tokio::test]
async fn kill_fires_once_before_or_after_await() {
  let kill = Kill::default();
  assert!(!kill.flag().load(std::sync::atomic::Ordering::Relaxed));
  kill.fire();
  assert!(kill.flag().load(std::sync::atomic::Ordering::Relaxed));
  kill.fired().await;
}

#[test]
fn an_error_is_bounded_at_a_character_boundary() {
  // A two-byte character straddles the name's bound: the cut stops before it.
  let name = format!("{}\u{E9}", "n".repeat(MAX_ERROR_NAME_BYTES - 1));
  let message = "m".repeat(MAX_ERROR_MESSAGE_BYTES + 1);
  let stack = "s".repeat(MAX_ERROR_STACK_BYTES * 2);
  let error = CallError::bounded(name, message, Some(stack), None, true);
  assert_eq!(error.name(), "n".repeat(MAX_ERROR_NAME_BYTES - 1));
  assert_eq!(error.message().len(), MAX_ERROR_MESSAGE_BYTES);
  assert_eq!(error.stack().map(str::len), Some(MAX_ERROR_STACK_BYTES));
  assert!(error.dom_exception());
  let short = CallError::bounded("TypeError".into(), "bad".into(), None, None, false).into_parts();
  assert_eq!((short.name.as_str(), short.message.as_str(), short.stack), ("TypeError", "bad", None));
  // An internal failure's message is bounded too.
  let crate::isolate::Thrown::Error(internal) = crate::isolate::Thrown::from("x".repeat(MAX_ERROR_MESSAGE_BYTES * 2))
  else {
    panic!("a message is an error");
  };
  assert_eq!(internal.message().len(), MAX_ERROR_MESSAGE_BYTES);
}
