// The paint policy lattice sets on the window's platform state: alloy holds
// no budget or cap until told, and lattice chooses its own. The snapshot
// raster budget is a runtime policy (policy::RuntimePolicies): its default
// applies without an app choice, the app's choice applies, and a hand-back
// or a new engine returns to the default.
use std::sync::mpsc::channel;
use std::sync::Arc;
use std::time::Duration;

use crate::policy::{PolicySource, RuntimePolicies, SNAPSHOT_RASTER_BUDGET};
use crate::{apply_paint_policy, TEXT_ATLAS_MAX_SIDE};
use alloy::rendertree::PlatformContext;

// An app's budget in this test, ms: any value other than the default.
const APP_BUDGET_MS: u64 = 9;

#[test]
fn the_platform_takes_lattices_snapshot_raster_budget() {
  let platform = Arc::new(PlatformContext::new(Vec::new()));
  assert_eq!(platform.snapshot_raster_budget(), None, "alloy chooses no budget of its own");
  let (tx, _rx) = channel();
  let _policies = RuntimePolicies::new(tx, platform.clone());
  assert_eq!(platform.snapshot_raster_budget(), Some(SNAPSHOT_RASTER_BUDGET));
}

#[test]
fn the_apps_snapshot_raster_budget_applies_and_hands_back() {
  let platform = Arc::new(PlatformContext::new(Vec::new()));
  let (tx, _rx) = channel();
  let mut policies = RuntimePolicies::new(tx, platform.clone());
  let app = Duration::from_millis(APP_BUDGET_MS);
  assert!(policies.set_snapshot_raster_budget_app(Some(Some(app))).value);
  assert_eq!(platform.snapshot_raster_budget(), Some(app));
  assert_eq!(policies.snapshot().snapshot_raster_budget, (Some(app), PolicySource::App));
  // No budget.
  policies.set_snapshot_raster_budget_app(Some(None));
  assert_eq!(platform.snapshot_raster_budget(), None);
  // null hands back.
  policies.set_snapshot_raster_budget_app(None);
  assert_eq!(platform.snapshot_raster_budget(), Some(SNAPSHOT_RASTER_BUDGET));
  assert_eq!(policies.snapshot().snapshot_raster_budget, (Some(SNAPSHOT_RASTER_BUDGET), PolicySource::Runtime));
  // A new engine clears the app's choice.
  policies.set_snapshot_raster_budget_app(Some(None));
  policies.clear_app();
  assert_eq!(platform.snapshot_raster_budget(), Some(SNAPSHOT_RASTER_BUDGET));
}

#[test]
fn the_platform_takes_lattices_text_atlas_side_cap() {
  let platform = PlatformContext::new(Vec::new());
  apply_paint_policy(&platform);
  assert_eq!(platform.text_atlas().side_cap(), TEXT_ATLAS_MAX_SIDE);
}
