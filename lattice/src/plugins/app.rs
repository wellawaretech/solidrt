use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use flux::rquickjs::module::{Declarations, Exports, ModuleDef};
use flux::rquickjs::{Ctx, Exception, Function, JsLifetime, Object, Value};
use flux::ExecHandle;

use crate::policy::{GarbageCollection, PolicySnapshot, PowerPreference, RuntimePolicies};

// The `sol:app` module: the running application's own surface. exit() ends
// the current app instance, background() leaves it to the OS without ending
// it. What either means is the host's policy (see ExitPolicy in lib.rs): a
// client with an app running returns to the player for both; at the player
// root and in the standalone runtime, exit quits (on Android by finishing
// the activity) and background hands the client to the OS (moveTaskToBack
// on Android, a minimized window on desktop). The quit hook is not run
// here: core's exit() wrapper dispatches onQuit and calls the verb once the
// handlers settled, so this stays the bare native end. Not the player-only
// store surface - that is `sol:apps`.
//
// It is also the write path of lattice's native runtime policies
// (policy.rs): setFramePacing(), setCadenceHold() with resetCadenceHold(),
// setSnapshotRasterBudget(), setPowerPreference() and
// setGarbageCollection() are the app's layer of each. The read path is the sticky `runtimePolicies` event emitted here (emit_runtime_policies):
// the values in force and who chose each, re-sent whole on every change.

// The app control installed as context userdata: the engine-agnostic
// closures, so this module never references runner policy directly.
#[derive(Clone, JsLifetime)]
pub struct AppControl(#[qjs(skip_trace)] Rc<AppControlInner>);

pub struct AppControlInner {
  pub exit: Box<dyn Fn()>,
  pub background: Box<dyn Fn()>,
  /// The app's cadence-hold choice; None hands it back to the default.
  /// Each policy setter answers the policies in force when the write
  /// changed a value in force or its source, for the event.
  pub set_cadence_hold: Box<dyn Fn(Option<alloy::CadenceHold>) -> Option<PolicySnapshot>>,
  pub reset_cadence_hold: Box<dyn Fn()>,
  /// The app's frame-pacing mode; None hands it back to the default.
  pub set_frame_pacing: Box<dyn Fn(Option<alloy::FramePacing>) -> Option<PolicySnapshot>>,
  /// The app's snapshot raster budget: the outer None hands it back to the
  /// default, `Some(None)` is no budget.
  pub set_snapshot_raster_budget: Box<dyn Fn(Option<Option<Duration>>) -> Option<PolicySnapshot>>,
  /// The app's power preference; None hands it back to the default.
  pub set_power_preference: Box<dyn Fn(Option<PowerPreference>) -> Option<PolicySnapshot>>,
  /// The garbage-collection policy in force, which the app's fields go over.
  pub garbage_collection: Box<dyn Fn() -> GarbageCollection>,
  /// The app's garbage-collection policy; None hands it back to the default.
  pub set_garbage_collection: Box<dyn Fn(Option<GarbageCollection>) -> Option<PolicySnapshot>>,
}

impl AppControl {
  pub fn new(inner: AppControlInner) -> Self {
    Self(Rc::new(inner))
  }
}

// Installs the app control as userdata. Wired from lib.rs on every engine
// build (all builds, unlike the go-only sol:apps control).
pub fn install(ctx: &Ctx<'_>, control: AppControl) {
  ctx.store_userdata(control).expect("store app control");
}

fn exit_impl(ctx: Ctx<'_>) -> flux::rquickjs::Result<()> {
  let Some(control) = ctx.userdata::<AppControl>().map(|c| c.clone()) else {
    return Err(Exception::throw_message(&ctx, "sol:app is not available in this build"));
  };
  (control.0.exit)();
  Ok(())
}

fn background_impl(ctx: Ctx<'_>) -> flux::rquickjs::Result<()> {
  let Some(control) = ctx.userdata::<AppControl>().map(|c| c.clone()) else {
    return Err(Exception::throw_message(&ctx, "sol:app is not available in this build"));
  };
  (control.0.background)();
  Ok(())
}

// The runtime policies in force (policy.rs) on the sticky
// "runtimePolicies" event, from the engine loop (an engine build, an
// input-device change, a new placement of the frame threads). They are read
// when the engine runs the emit, not when it is queued: a setter the app
// calls in between emits at once, and an older record would overwrite its
// answer for good. A JS object, not JSON text, so a budget of no budget is a
// real Infinity.
pub fn emit_runtime_policies(exec: &ExecHandle, policies: &Arc<Mutex<RuntimePolicies>>) {
  let policies = policies.clone();
  exec.exec(move |ctx| {
    let snapshot = policies.lock().expect("runtime policies lock poisoned").snapshot();
    emit_runtime_policies_in(&ctx, snapshot)
  });
}

// `{ framePacing: { mode, source }, cadenceHold: { policy, source },
// snapshotRasterBudget: { ms, source }, powerPreference: { mode, placement,
// source }, garbageCollection: { atRest, headroom, source } }`, the shape app.d.ts declares
// (RuntimePoliciesEvent).
fn emit_runtime_policies_in(ctx: &Ctx<'_>, snapshot: PolicySnapshot) {
  let member = |source: crate::policy::PolicySource| {
    let obj = Object::new(ctx.clone()).expect("create object");
    obj.set("source", source.name()).expect("set source");
    obj
  };
  let (mode, source) = snapshot.frame_pacing;
  let frame_pacing = member(source);
  let mode = match mode {
    alloy::FramePacing::VsyncLocked => "vsyncLocked",
    alloy::FramePacing::SwapPaced => "swapPaced",
  };
  frame_pacing.set("mode", mode).expect("set mode");
  let (policy, source) = snapshot.cadence_hold;
  let cadence_hold = member(source);
  match policy {
    alloy::CadenceHold::Off => cadence_hold.set("policy", "off"),
    alloy::CadenceHold::Auto { .. } => cadence_hold.set("policy", "auto"),
    alloy::CadenceHold::Fixed(k) => cadence_hold.set("policy", k),
  }
  .expect("set policy");
  let (budget, source) = snapshot.snapshot_raster_budget;
  let snapshot_raster_budget = member(source);
  let ms = budget.map_or(f64::INFINITY, |budget| budget.as_secs_f64() * MS_PER_SECOND);
  snapshot_raster_budget.set("ms", ms).expect("set ms");
  let (preference, source) = snapshot.power_preference;
  let power_preference = member(source);
  power_preference.set("mode", preference.name()).expect("set mode");
  let placement = match snapshot.frame_placement {
    alloy::FramePlacement::FastCores => "fastCores",
    alloy::FramePlacement::Os => "os",
  };
  power_preference.set("placement", placement).expect("set placement");
  let (collection, source) = snapshot.garbage_collection;
  let garbage_collection = member(source);
  garbage_collection.set("atRest", collection.at_rest).expect("set atRest");
  let headroom = collection.headroom.map_or(f64::INFINITY, |bytes| bytes as f64);
  garbage_collection.set("headroom", headroom).expect("set headroom");
  let obj = Object::new(ctx.clone()).expect("create object");
  obj.set("framePacing", frame_pacing).expect("set framePacing");
  obj.set("cadenceHold", cadence_hold).expect("set cadenceHold");
  obj.set("snapshotRasterBudget", snapshot_raster_budget).expect("set snapshotRasterBudget");
  obj.set("powerPreference", power_preference).expect("set powerPreference");
  obj.set("garbageCollection", garbage_collection).expect("set garbageCollection");
  flux::emit_sticky(ctx, "runtimePolicies", obj);
}

const MS_PER_SECOND: f64 = 1000.0;

fn app_control(ctx: &Ctx<'_>) -> flux::rquickjs::Result<AppControl> {
  match ctx.userdata::<AppControl>() {
    Some(control) => Ok(control.clone()),
    None => Err(Exception::throw_message(ctx, "sol:app is not available in this build")),
  }
}

// What a bad argument was, for a setter's TypeError: a string quoted, a
// number as written, anything else by its type name.
fn described(value: &Value<'_>) -> flux::rquickjs::Result<String> {
  if let Some(text) = value.as_string() {
    return Ok(format!("\"{}\"", text.to_string()?));
  }
  if let Some(n) = value.as_number() {
    return Ok(match n {
      f64::INFINITY => "Infinity".to_string(),
      f64::NEG_INFINITY => "-Infinity".to_string(),
      n => n.to_string(),
    });
  }
  Ok(value.type_name().to_string())
}

// setCadenceHold(policy): "off", "auto", a whole number of refreshes (at
// least 1), or null (the choice back to the runtime). The applied state
// comes back on the sticky "cadenceHold" event, its source on
// "runtimePolicies".
fn set_cadence_hold_impl<'js>(ctx: Ctx<'js>, policy: Value<'js>) -> flux::rquickjs::Result<()> {
  let control = app_control(&ctx)?;
  let expected = |got: String| {
    Exception::throw_type(
      &ctx,
      &format!(
        "setCadenceHold: expected \"off\", \"auto\", a whole number of refreshes (at least 1) or null, got {got}"
      ),
    )
  };
  let hold = if policy.is_null() {
    None
  } else if let Some(name) = policy.as_string() {
    match name.to_string()?.as_str() {
      "off" => Some(alloy::CadenceHold::Off),
      "auto" => Some(crate::cadence::auto()),
      _ => return Err(expected(described(&policy)?)),
    }
  } else if let Some(n) = policy.as_number() {
    if n.fract() != 0.0 || n < 1.0 || n > u32::MAX as f64 {
      return Err(expected(described(&policy)?));
    }
    Some(alloy::CadenceHold::Fixed(n as u32))
  } else {
    return Err(expected(described(&policy)?));
  };
  if let Some(snapshot) = (control.0.set_cadence_hold)(hold) {
    emit_runtime_policies_in(&ctx, snapshot);
  }
  Ok(())
}

// setFramePacing(mode): "vsyncLocked", "swapPaced", or null (the choice back
// to the runtime). The mode in force comes back on "runtimePolicies".
fn set_frame_pacing_impl<'js>(ctx: Ctx<'js>, mode: Value<'js>) -> flux::rquickjs::Result<()> {
  let control = app_control(&ctx)?;
  let parsed = match mode.as_string() {
    Some(name) => crate::policy::parse_frame_pacing(&name.to_string()?).map(Some),
    None if mode.is_null() => Some(None),
    None => None,
  };
  let Some(mode) = parsed else {
    return Err(Exception::throw_type(
      &ctx,
      &format!("setFramePacing: expected \"vsyncLocked\", \"swapPaced\" or null, got {}", described(&mode)?),
    ));
  };
  if let Some(snapshot) = (control.0.set_frame_pacing)(mode) {
    emit_runtime_policies_in(&ctx, snapshot);
  }
  Ok(())
}

// setSnapshotRasterBudget(ms): milliseconds of deferrable snapshot
// re-rasters per paint walk (finite, zero or more), Infinity for no budget,
// or null (the choice back to the runtime). The budget in force comes back
// on "runtimePolicies".
fn set_snapshot_raster_budget_impl<'js>(ctx: Ctx<'js>, ms: Value<'js>) -> flux::rquickjs::Result<()> {
  let control = app_control(&ctx)?;
  let parsed = match ms.as_number() {
    _ if ms.is_null() => Some(None),
    Some(n) if n == f64::INFINITY => Some(Some(None)),
    // try_from, never from_secs_f64, which panics past Duration's range:
    // such a value is the same TypeError.
    Some(n) if n >= 0.0 => Duration::try_from_secs_f64(n / MS_PER_SECOND).ok().map(|d| Some(Some(d))),
    _ => None,
  };
  let Some(budget) = parsed else {
    return Err(Exception::throw_type(
      &ctx,
      &format!(
        "setSnapshotRasterBudget: expected milliseconds (a finite number of zero or more), Infinity (no budget) or null, got {}",
        described(&ms)?
      ),
    ));
  };
  if let Some(snapshot) = (control.0.set_snapshot_raster_budget)(budget) {
    emit_runtime_policies_in(&ctx, snapshot);
  }
  Ok(())
}

// setPowerPreference(mode): "high-performance", "low-power", or null (the
// choice back to the runtime). The mode in force and where it put the frame
// threads come back on "runtimePolicies".
fn set_power_preference_impl<'js>(ctx: Ctx<'js>, mode: Value<'js>) -> flux::rquickjs::Result<()> {
  let control = app_control(&ctx)?;
  let parsed = match mode.as_string() {
    Some(name) => PowerPreference::parse(&name.to_string()?).map(Some),
    None if mode.is_null() => Some(None),
    None => None,
  };
  let Some(preference) = parsed else {
    return Err(Exception::throw_type(
      &ctx,
      &format!("setPowerPreference: expected \"high-performance\", \"low-power\" or null, got {}", described(&mode)?),
    ));
  };
  if let Some(snapshot) = (control.0.set_power_preference)(preference) {
    emit_runtime_policies_in(&ctx, snapshot);
  }
  Ok(())
}

// setGarbageCollection(options): { atRest, headroom }, the given fields over
// the policy in force, or null (the choice back to the runtime). atRest is a
// boolean, headroom bytes (zero or more), Infinity for no bound. The policy
// in force comes back on "runtimePolicies".
fn set_garbage_collection_impl<'js>(ctx: Ctx<'js>, options: Value<'js>) -> flux::rquickjs::Result<()> {
  let control = app_control(&ctx)?;
  let expected = |what: &str, got: &Value<'js>| -> flux::rquickjs::Result<()> {
    Err(Exception::throw_type(&ctx, &format!("setGarbageCollection: expected {what}, got {}", described(got)?)))
  };
  let collection = if options.is_null() {
    None
  } else {
    let Some(fields) = options.as_object() else {
      return expected("{ atRest, headroom } or null", &options);
    };
    let mut collection = (control.0.garbage_collection)();
    let at_rest: Value = fields.get("atRest")?;
    match at_rest.as_bool() {
      Some(at_rest) => collection.at_rest = at_rest,
      None if at_rest.is_undefined() => {}
      None => return expected("a boolean for atRest", &at_rest),
    }
    let headroom: Value = fields.get("headroom")?;
    match headroom.as_number() {
      Some(f64::INFINITY) => collection.headroom = None,
      Some(bytes) if bytes >= 0.0 => collection.headroom = Some(bytes as usize),
      None if headroom.is_undefined() => {}
      _ => return expected("bytes (a finite number of zero or more) or Infinity (no bound) for headroom", &headroom),
    }
    Some(collection)
  };
  if let Some(snapshot) = (control.0.set_garbage_collection)(collection) {
    flux::heap::set_headroom(&ctx, snapshot.garbage_collection.0.headroom_bytes());
    emit_runtime_policies_in(&ctx, snapshot);
  }
  Ok(())
}

// resetCadenceHold(): end the hold the runtime learned, at once, keeping the
// policy.
fn reset_cadence_hold_impl(ctx: Ctx<'_>) -> flux::rquickjs::Result<()> {
  let control = app_control(&ctx)?;
  (control.0.reset_cadence_hold)();
  Ok(())
}

pub struct SolAppModule;

impl ModuleDef for SolAppModule {
  fn declare<'js>(decl: &Declarations<'js>) -> flux::rquickjs::Result<()> {
    decl.declare("exit")?;
    decl.declare("background")?;
    decl.declare("setCadenceHold")?;
    decl.declare("resetCadenceHold")?;
    decl.declare("setFramePacing")?;
    decl.declare("setSnapshotRasterBudget")?;
    decl.declare("setPowerPreference")?;
    decl.declare("setGarbageCollection")?;
    Ok(())
  }

  fn evaluate<'js>(ctx: &Ctx<'js>, exports: &Exports<'js>) -> flux::rquickjs::Result<()> {
    exports.export("exit", Function::new(ctx.clone(), exit_impl)?)?;
    exports.export("background", Function::new(ctx.clone(), background_impl)?)?;
    exports.export("setCadenceHold", Function::new(ctx.clone(), set_cadence_hold_impl)?)?;
    exports.export("resetCadenceHold", Function::new(ctx.clone(), reset_cadence_hold_impl)?)?;
    exports.export("setFramePacing", Function::new(ctx.clone(), set_frame_pacing_impl)?)?;
    exports.export("setSnapshotRasterBudget", Function::new(ctx.clone(), set_snapshot_raster_budget_impl)?)?;
    exports.export("setPowerPreference", Function::new(ctx.clone(), set_power_preference_impl)?)?;
    exports.export("setGarbageCollection", Function::new(ctx.clone(), set_garbage_collection_impl)?)?;
    Ok(())
  }
}
