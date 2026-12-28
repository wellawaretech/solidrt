// The runtime policies' layers (policy.rs): which value is in force, who
// chose it, what a write changed, and which changes reach alloy.

use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex, PoisonError};

use crate::policy::{
  parse_frame_pacing, Changed, GarbageCollection, Layered, PolicySource, PowerPreference, RuntimePolicies,
  DEFAULT_GARBAGE_COLLECTION, SNAPSHOT_RASTER_BUDGET,
};
use alloy::rendertree::PlatformContext;
use alloy::{AlloyCommand, FramePacing};

// Plain values for the layers: a default, the app's, the env's.
const DEFAULT: u8 = 1;
const OTHER_DEFAULT: u8 = 2;
const APP: u8 = 3;
const ENV: u8 = 4;

const VALUE_ONLY: Changed = Changed { value: true, source: false };
const SOURCE_ONLY: Changed = Changed { value: false, source: true };
const BOTH: Changed = Changed { value: true, source: true };

// The frame-pacing modes the policies sent alloy since the last read.
fn pacing_sent(rx: &Receiver<AlloyCommand>) -> Vec<FramePacing> {
  rx.try_iter()
    .filter_map(|c| match c {
      AlloyCommand::SetFramePacing(mode) => Some(mode),
      _ => None,
    })
    .collect()
}

fn policies() -> (RuntimePolicies, Receiver<AlloyCommand>, Arc<PlatformContext>) {
  let (tx, rx) = channel();
  let platform = Arc::new(PlatformContext::new(Vec::new()));
  (RuntimePolicies::new(tx, platform.clone()), rx, platform)
}

#[test]
fn layers_in_order() {
  let mut l = Layered::new(DEFAULT);
  assert_eq!((l.effective(), l.source()), (DEFAULT, PolicySource::Runtime));
  assert_eq!(l.set_app(Some(APP)), BOTH);
  assert_eq!((l.effective(), l.source()), (APP, PolicySource::App));
  assert_eq!(l.set_env(ENV), BOTH);
  assert_eq!((l.effective(), l.source()), (ENV, PolicySource::Env));
  assert_eq!(l.env(), Some(ENV));
}

#[test]
fn a_default_resent_unchanged_changes_nothing() {
  let mut l = Layered::new(DEFAULT);
  assert_eq!(l.set_default(OTHER_DEFAULT), VALUE_ONLY);
  assert_eq!(l.set_default(OTHER_DEFAULT), Changed::default());
  // Under the app's choice a default move changes nothing in force: an
  // input device plugged in leaves the app's choice.
  l.set_app(Some(APP));
  assert_eq!(l.set_default(DEFAULT), Changed::default());
  assert_eq!((l.effective(), l.source()), (APP, PolicySource::App));
}

#[test]
fn an_app_choice_equal_to_the_default_changes_the_source_only() {
  let mut l = Layered::new(DEFAULT);
  assert_eq!(l.set_app(Some(DEFAULT)), SOURCE_ONLY);
  assert_eq!(l.source(), PolicySource::App);
}

#[test]
fn clear_app_returns_to_the_default() {
  let mut l = Layered::new(DEFAULT);
  l.set_app(Some(APP));
  assert_eq!(l.clear_app(), BOTH);
  assert_eq!((l.effective(), l.source()), (DEFAULT, PolicySource::Runtime));
  assert_eq!(l.clear_app(), Changed::default());
}

#[test]
fn the_env_override_wins_and_the_app_waits() {
  let mut l = Layered::new(DEFAULT);
  l.set_env(ENV);
  assert_eq!(l.set_app(Some(APP)), Changed::default());
  assert_eq!((l.effective(), l.source()), (ENV, PolicySource::Env));
  assert_eq!(l.set_app(None), Changed::default());
}

#[test]
fn frame_pacing_names() {
  assert_eq!(parse_frame_pacing("vsyncLocked"), Some(FramePacing::VsyncLocked));
  assert_eq!(parse_frame_pacing("swapPaced"), Some(FramePacing::SwapPaced));
  assert_eq!(parse_frame_pacing("swap"), None);
  assert_eq!(parse_frame_pacing(" swapPaced"), None, "the JS name is exact; the env reader trims");
}

#[test]
fn the_budget_default_reaches_the_platform_and_the_app_overrides_it() {
  let (mut p, _rx, platform) = policies();
  assert_eq!(platform.snapshot_raster_budget(), Some(SNAPSHOT_RASTER_BUDGET));
  assert!(p.set_snapshot_raster_budget_app(Some(None)).any());
  assert_eq!(platform.snapshot_raster_budget(), None);
  assert!(p.clear_app().any());
  assert_eq!(platform.snapshot_raster_budget(), Some(SNAPSHOT_RASTER_BUDGET));
  assert_eq!(p.snapshot().snapshot_raster_budget.1, PolicySource::Runtime);
}

#[test]
fn frame_pacing_reaches_alloy_only_on_a_change_in_force() {
  let (mut p, rx, _platform) = policies();
  // A touch default agrees with alloy's start: nothing sent.
  assert_eq!(p.set_frame_pacing_default(true), Changed::default());
  assert_eq!(pacing_sent(&rx), vec![]);
  assert_eq!(p.set_frame_pacing_default(false), VALUE_ONLY);
  assert_eq!(pacing_sent(&rx), vec![FramePacing::SwapPaced]);
  // The app's choice equal to the mode in force: nothing sent, but the
  // source is the app's.
  assert_eq!(p.set_frame_pacing_app(Some(FramePacing::SwapPaced)), SOURCE_ONLY);
  assert_eq!(pacing_sent(&rx), vec![]);
  assert_eq!(p.snapshot().frame_pacing, (FramePacing::SwapPaced, PolicySource::App));
  // The app's choice survives a default move.
  p.set_frame_pacing_app(Some(FramePacing::VsyncLocked));
  assert_eq!(pacing_sent(&rx), vec![FramePacing::VsyncLocked]);
  assert_eq!(p.set_frame_pacing_default(true), Changed::default());
  assert_eq!(p.set_frame_pacing_default(false), Changed::default());
  // A new engine sends the default back.
  assert!(p.clear_app().value);
  assert_eq!(pacing_sent(&rx), vec![FramePacing::SwapPaced]);
  assert_eq!(p.snapshot().frame_pacing, (FramePacing::SwapPaced, PolicySource::Runtime));
}

#[test]
fn the_frame_pacing_env_override_wins() {
  let (mut p, rx, _platform) = policies();
  p.set_frame_pacing_env(FramePacing::SwapPaced);
  assert_eq!(pacing_sent(&rx), vec![FramePacing::SwapPaced]);
  assert_eq!(p.set_frame_pacing_app(Some(FramePacing::VsyncLocked)), Changed::default());
  assert_eq!(p.set_frame_pacing_default(true), Changed::default());
  assert_eq!(pacing_sent(&rx), vec![]);
  assert_eq!(p.snapshot().frame_pacing, (FramePacing::SwapPaced, PolicySource::Env));
}

#[test]
fn power_preference_names() {
  for preference in [PowerPreference::HighPerformance, PowerPreference::LowPower] {
    assert_eq!(PowerPreference::parse(preference.name()), Some(preference));
  }
  assert_eq!(PowerPreference::parse("default"), None);
  assert_eq!(PowerPreference::parse(" low-power"), None, "the JS name is exact; the env reader trims");
}

#[test]
fn the_power_preference_is_high_performance_until_the_app_chooses() {
  let (mut p, _rx, _platform) = policies();
  assert_eq!(p.snapshot().power_preference, (PowerPreference::HighPerformance, PolicySource::Runtime));
  assert_eq!(p.set_power_preference_app(Some(PowerPreference::HighPerformance)), SOURCE_ONLY);
  assert!(p.set_power_preference_app(Some(PowerPreference::LowPower)).value);
  assert_eq!(p.snapshot().power_preference, (PowerPreference::LowPower, PolicySource::App));
  assert_eq!(p.clear_app(), BOTH);
  assert_eq!(p.snapshot().power_preference, (PowerPreference::HighPerformance, PolicySource::Runtime));
}

#[test]
fn the_power_preference_env_override_wins() {
  let (mut p, _rx, _platform) = policies();
  assert_eq!(p.set_power_preference_env(PowerPreference::LowPower), BOTH);
  assert_eq!(p.set_power_preference_app(Some(PowerPreference::HighPerformance)), Changed::default());
  assert_eq!(p.snapshot().power_preference, (PowerPreference::LowPower, PolicySource::Env));
}

// An emit waits in the engine's queue behind the app's own code. A setter
// that runs there emits its answer first, so the queued record must have it
// too: the last record is the one the app keeps.
#[test]
fn a_queued_record_has_the_choice_made_since() {
  let (policies, _rx, _platform) = policies();
  let policies = Arc::new(Mutex::new(policies));
  let lines = Arc::new(Mutex::new(Vec::new()));
  let engine = {
    let lines = lines.clone();
    flux::FluxEngine::builder()
      .module("sol:events", crate::plugins::events::SolEventsModule)
      .logger(move |_, _, message| lines.lock().unwrap_or_else(PoisonError::into_inner).push(message.to_string()))
      .build()
  };
  let exec = engine.exec_handle();
  let entry = r#"
    import { on } from "sol:events"
    let off = on("runtimePolicies", ({ powerPreference: { mode, source } }) => { off(); console.log(`${mode} ${source}`) })
  "#;
  let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime");
  let local = tokio::task::LocalSet::new();
  runtime.block_on(local.run_until(engine.eval_module_or(
    flux::ENTRY_MODULE.to_string(),
    flux::ModuleCode::Source(entry.to_string()),
    // The app has subscribed: an emit is queued, and its setter runs before it.
    move |_, _| {
      crate::plugins::app::emit_runtime_policies(&exec, &policies);
      policies.lock().unwrap_or_else(PoisonError::into_inner).set_power_preference_app(Some(PowerPreference::LowPower));
    },
    |_| {},
  )));
  let lines = lines.lock().unwrap_or_else(PoisonError::into_inner).clone();
  assert_eq!(lines, vec!["low-power app".to_string()]);
}

#[test]
fn the_garbage_collection_policy_is_the_apps_until_a_new_engine() {
  let (mut p, _rx, _platform) = policies();
  let app = GarbageCollection { at_rest: false, headroom: None };
  assert_eq!(p.snapshot().garbage_collection, (DEFAULT_GARBAGE_COLLECTION, PolicySource::Runtime));
  assert_eq!(p.set_garbage_collection_app(Some(app)), BOTH);
  assert_eq!(p.garbage_collection(), app);
  assert_eq!(app.headroom_bytes(), usize::MAX, "no bound");
  assert_eq!(p.snapshot().garbage_collection, (app, PolicySource::App));
  assert!(p.clear_app().any());
  assert_eq!(p.garbage_collection(), DEFAULT_GARBAGE_COLLECTION);
}
