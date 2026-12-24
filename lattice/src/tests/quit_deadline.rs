use std::time::Duration;

use crate::{quit_hook_deadline, QUIT_END_MARGIN, QUIT_HOOK_UNBOUNDED_DEADLINE};

/// The hook and the process end share the platform's budget.
#[test]
fn a_budget_leaves_room_for_the_process_end() {
  let budget = Duration::from_millis(1000);
  assert_eq!(quit_hook_deadline(Some(budget)), budget - QUIT_END_MARGIN);
}

/// A budget smaller than the process end leaves the hook no time, not a
/// negative one.
#[test]
fn a_budget_under_the_margin_leaves_nothing() {
  assert_eq!(quit_hook_deadline(Some(QUIT_END_MARGIN / 2)), Duration::ZERO);
}

#[test]
fn no_budget_takes_our_own_bound() {
  assert_eq!(quit_hook_deadline(None), QUIT_HOOK_UNBOUNDED_DEADLINE);
}
