// Virtual time: setTimeout/setInterval on the embedder-driven timeline
// (install_virtual_time / advance_virtual_time), driven through the real JS
// globals. The tokio wall-clock path is untouched by design - virtual mode
// only exists where an embedder installed it - so these tests cover the
// virtual branch only.

use rquickjs::{Context, Ctx, Runtime};

use crate::pending::PendingOps;
use std::time::Duration;

use crate::standards_plugins::time::{
  advance_virtual_time, idle_due, install_idle_periods, install_virtual_time, run_idle_period, set_virtual_now_source,
};

fn with_virtual_ctx(f: impl FnOnce(&Ctx<'_>)) {
  let rt = Runtime::new().expect("js runtime");
  let context = Context::full(&rt).expect("js context");
  context.with(|ctx| {
    ctx.store_userdata(PendingOps::new()).expect("store pending ops");
    crate::standards_plugins::time::init(&ctx);
    install_virtual_time(&ctx, 0.0);
    ctx.eval::<(), _>("globalThis.log = []").expect("init log");
    f(&ctx);
  });
}

fn log(ctx: &Ctx<'_>) -> String {
  ctx.eval("log.join(',')").expect("read log")
}

#[test]
fn timeout_fires_at_deadline_once() {
  with_virtual_ctx(|ctx| {
    ctx.eval::<(), _>("setTimeout(() => log.push('a'), 100)").expect("register");
    advance_virtual_time(ctx, 99.0);
    assert_eq!(log(ctx), "");
    advance_virtual_time(ctx, 100.0);
    assert_eq!(log(ctx), "a");
    advance_virtual_time(ctx, 500.0);
    assert_eq!(log(ctx), "a");
  });
}

// `setTimeout(handler, timeout, ...arguments)`: the arguments reach the
// callback on the virtual timeline as on the wall clock.
#[test]
fn extra_arguments_reach_the_callback() {
  with_virtual_ctx(|ctx| {
    ctx
      .eval::<(), _>(
        "setTimeout((a, b) => log.push(a + b), 10, 'x', 'y'); \
         let n = 0; let id = setInterval((s) => { log.push(s + ++n); if (n === 2) clearInterval(id) }, 4, 'i')",
      )
      .expect("register");
    advance_virtual_time(ctx, 4.0);
    advance_virtual_time(ctx, 8.0);
    assert_eq!(log(ctx), "i1,i2");
    advance_virtual_time(ctx, 10.0);
    assert_eq!(log(ctx), "i1,i2,xy");
  });
}

// An interval that clears itself in its callback does not fire again, past
// its next deadlines.
#[test]
fn a_self_clearing_interval_does_not_fire_again() {
  with_virtual_ctx(|ctx| {
    ctx.eval::<(), _>("let id = setInterval(() => { log.push('i'); clearInterval(id) }, 10)").expect("register");
    advance_virtual_time(ctx, 10.0);
    advance_virtual_time(ctx, 20.0);
    advance_virtual_time(ctx, 35.0);
    assert_eq!(log(ctx), "i");
  });
}

// The web default: no delay (or undefined, null, a negative one) is 0, so
// the callback runs on the next advance, and never throws at registration.
#[test]
fn omitted_delay_means_zero() {
  with_virtual_ctx(|ctx| {
    ctx
      .eval::<(), _>(
        "setTimeout(() => log.push('none')); setTimeout(() => log.push('undef'), undefined); \
         setTimeout(() => log.push('neg'), -5); setInterval(() => log.push('i'))",
      )
      .expect("register");
    assert_eq!(log(ctx), "");
    advance_virtual_time(ctx, 1.0);
    assert_eq!(log(ctx), "none,undef,neg,i");
  });
}

#[test]
fn due_timers_fire_in_deadline_order() {
  with_virtual_ctx(|ctx| {
    ctx
      .eval::<(), _>("setTimeout(() => log.push('late'), 100); setTimeout(() => log.push('early'), 60)")
      .expect("register");
    // One advance past both deadlines: deadline order, not registration order.
    advance_virtual_time(ctx, 100.0);
    assert_eq!(log(ctx), "early,late");
  });
}

#[test]
fn interval_fires_once_per_advance_and_rearms() {
  with_virtual_ctx(|ctx| {
    ctx.eval::<(), _>("setInterval(() => log.push('i'), 50)").expect("register");
    // Four periods elapse in one advance: missed periods collapse into one
    // firing instead of storming.
    advance_virtual_time(ctx, 200.0);
    assert_eq!(log(ctx), "i");
    // Re-armed one period past the advance that fired it.
    advance_virtual_time(ctx, 249.0);
    assert_eq!(log(ctx), "i");
    advance_virtual_time(ctx, 250.0);
    assert_eq!(log(ctx), "i,i");
  });
}

#[test]
fn clear_timeout_and_interval_cancel() {
  with_virtual_ctx(|ctx| {
    ctx
      .eval::<(), _>(
        "let t = setTimeout(() => log.push('t'), 50); let i = setInterval(() => log.push('i'), 50); \
         clearTimeout(t); clearInterval(i)",
      )
      .expect("register and cancel");
    advance_virtual_time(ctx, 1000.0);
    assert_eq!(log(ctx), "");
  });
}

#[test]
fn registration_during_callback_waits_for_next_advance() {
  with_virtual_ctx(|ctx| {
    // A zero-delay self-rescheduling timeout: one firing per advance, like
    // one task-queue turn - never a loop within a single advance.
    ctx
      .eval::<(), _>("function again() { log.push('x'); setTimeout(again, 0) } setTimeout(again, 0)")
      .expect("register");
    advance_virtual_time(ctx, 16.0);
    assert_eq!(log(ctx), "x");
    advance_virtual_time(ctx, 32.0);
    assert_eq!(log(ctx), "x,x");
  });
}

#[test]
fn cancel_inside_callback_stops_a_due_interval() {
  with_virtual_ctx(|ctx| {
    // Both due in the same advance; the first callback cancels the second
    // before it fires - the stale queue entry must be skipped.
    ctx
      .eval::<(), _>("globalThis.i = setInterval(() => log.push('i'), 60); setTimeout(() => { log.push('t'); clearInterval(i) }, 50)")
      .expect("register");
    advance_virtual_time(ctx, 100.0);
    assert_eq!(log(ctx), "t");
    advance_virtual_time(ctx, 1000.0);
    assert_eq!(log(ctx), "t");
  });
}

#[test]
fn time_never_rewinds() {
  with_virtual_ctx(|ctx| {
    advance_virtual_time(ctx, 100.0);
    ctx.eval::<(), _>("setTimeout(() => log.push('a'), 50)").expect("register");
    // A smaller reading than the current virtual now must not rewind the
    // timeline (deadline stays 150).
    advance_virtual_time(ctx, 40.0);
    assert_eq!(log(ctx), "");
    advance_virtual_time(ctx, 150.0);
    assert_eq!(log(ctx), "a");
  });
}

#[test]
fn schedule_anchors_to_the_now_source() {
  with_virtual_ctx(|ctx| {
    // A fresh reading between advances: a timer registered "at 50" measures
    // its delay from there, not from the last advance's reading (0).
    set_virtual_now_source(ctx, || 50.0);
    ctx.eval::<(), _>("setTimeout(() => log.push('a'), 100)").expect("register");
    advance_virtual_time(ctx, 149.0);
    assert_eq!(log(ctx), "");
    advance_virtual_time(ctx, 150.0);
    assert_eq!(log(ctx), "a");
  });
}

#[test]
fn lagging_now_source_never_schedules_into_the_past() {
  with_virtual_ctx(|ctx| {
    advance_virtual_time(ctx, 200.0);
    // A source reading behind the advance timeline is clamped to it, so the
    // timer still waits its full delay from the later of the two.
    set_virtual_now_source(ctx, || 50.0);
    ctx.eval::<(), _>("setTimeout(() => log.push('a'), 100)").expect("register");
    advance_virtual_time(ctx, 299.0);
    assert_eq!(log(ctx), "");
    advance_virtual_time(ctx, 300.0);
    assert_eq!(log(ctx), "a");
  });
}

// freeze_wall: performance.now() reads 0, and the calendar is the epoch
// plus the frame timeline through every way of asking for the current
// time; a Date built from arguments and the rest of Date are the engine's.
#[test]
fn a_frozen_wall_reads_zero_and_a_calendar_on_the_timeline() {
  use std::sync::atomic::{AtomicU64, Ordering};
  use std::sync::Arc;

  use crate::standards_plugins::time::{freeze_wall, Timeline};

  // 2000-01-01T00:00:00Z.
  const EPOCH_MS: f64 = 946_684_800_000.0;
  with_virtual_ctx(|ctx| {
    let frame_ms = Arc::new(AtomicU64::new(0));
    let reading = frame_ms.clone();
    ctx.store_userdata(Timeline::new(move || reading.load(Ordering::Relaxed) as f64)).expect("store timeline");
    freeze_wall(ctx, EPOCH_MS).expect("freeze the wall");
    let read = |ctx: &Ctx<'_>| -> String {
      ctx
        .eval(
          r#"[
            performance.now(),
            Date.now(),
            new Date().toISOString(),
            new Date().getTime() === Date.now(),
            typeof Date(),
            new Date(5).getTime(),
            new Date(2020, 0, 1) instanceof Date,
            new Date().constructor === Date,
            Date.UTC(2000, 0, 1),
            Date.parse("2000-01-01T00:00:00Z"),
          ].join("|")"#,
        )
        .expect("read the clocks")
    };
    assert_eq!(read(ctx), "0|946684800000|2000-01-01T00:00:00.000Z|true|string|5|true|true|946684800000|946684800000");
    frame_ms.store(1500, Ordering::Relaxed);
    assert_eq!(read(ctx), "0|946684801500|2000-01-01T00:00:01.500Z|true|string|5|true|true|946684800000|946684800000");
  });
}

// ----- Idle callbacks on a frame driver -----
// With `install_idle_periods` the idle periods are the driver's to run
// (`run_idle_period`), the way a frame runner does after each frame;
// the `timeout` rides the virtual timers.

fn with_idle_ctx(f: impl FnOnce(&Ctx<'_>)) {
  with_virtual_ctx(|ctx| {
    install_idle_periods(ctx);
    ctx
      .eval::<(), _>(
        "globalThis.idle = (opts) => requestIdleCallback((d) => \
           log.push('idle:' + d.didTimeout + ':' + (d.timeRemaining() <= 50)), opts)",
      )
      .expect("define idle");
    f(ctx);
  });
}

#[test]
fn idle_callback_runs_in_an_idle_period_not_with_the_timers() {
  with_idle_ctx(|ctx| {
    ctx.eval::<(), _>("idle()").expect("register");
    assert!(idle_due(ctx));
    advance_virtual_time(ctx, 100.0);
    assert_eq!(log(ctx), "");
    run_idle_period(ctx, None);
    assert_eq!(log(ctx), "idle:false:true");
    assert!(!idle_due(ctx));
  });
}

#[test]
fn idle_period_that_has_passed_runs_nothing() {
  with_idle_ctx(|ctx| {
    ctx.eval::<(), _>("idle()").expect("register");
    run_idle_period(ctx, Some(tokio::time::Instant::now() - Duration::from_millis(1)));
    assert_eq!(log(ctx), "");
    assert!(idle_due(ctx));
    run_idle_period(ctx, Some(tokio::time::Instant::now() + Duration::from_secs(1)));
    assert_eq!(log(ctx), "idle:false:true");
  });
}

#[test]
fn idle_callbacks_run_in_registration_order_and_a_reregistration_waits() {
  with_idle_ctx(|ctx| {
    ctx
      .eval::<(), _>("requestIdleCallback(() => { log.push('a'); requestIdleCallback(() => log.push('c')) }); idle()")
      .expect("register");
    run_idle_period(ctx, None);
    assert_eq!(log(ctx), "a,idle:false:true");
    run_idle_period(ctx, None);
    assert_eq!(log(ctx), "a,idle:false:true,c");
  });
}

#[test]
fn idle_timeout_runs_the_callback_as_a_timer_once() {
  with_idle_ctx(|ctx| {
    ctx.eval::<(), _>("idle({ timeout: 100 })").expect("register");
    advance_virtual_time(ctx, 99.0);
    assert_eq!(log(ctx), "");
    advance_virtual_time(ctx, 100.0);
    assert_eq!(log(ctx), "idle:true:true");
    assert!(!idle_due(ctx));
    run_idle_period(ctx, None);
    assert_eq!(log(ctx), "idle:true:true");
  });
}

#[test]
fn idle_period_drops_the_timeout() {
  with_idle_ctx(|ctx| {
    ctx.eval::<(), _>("idle({ timeout: 100 })").expect("register");
    run_idle_period(ctx, None);
    advance_virtual_time(ctx, 500.0);
    assert_eq!(log(ctx), "idle:false:true");
  });
}

#[test]
fn cancel_idle_callback_drops_the_timeout_too() {
  with_idle_ctx(|ctx| {
    ctx.eval::<(), _>("cancelIdleCallback(idle({ timeout: 10 }))").expect("register and cancel");
    assert!(!idle_due(ctx));
    advance_virtual_time(ctx, 50.0);
    run_idle_period(ctx, None);
    assert_eq!(log(ctx), "");
  });
}

// An unheld timer on the virtual timeline (the GUI host's path, as
// AbortSignal.timeout uses it): it fires on the advance that reaches it,
// takes no hold on the engine, and no clear of an app's timer reaches it.
#[test]
fn an_unheld_timer_fires_on_the_timeline_without_a_hold() {
  with_virtual_ctx(|ctx| {
    let timers = ctx.userdata::<crate::standards_plugins::time::Timers>().expect("timers").clone();
    let callback: rquickjs::Function = ctx.eval("() => log.push('unheld')").expect("callback");
    let app_id: u32 = ctx.eval("setTimeout(() => log.push('app'), 1000)").expect("an app timer");
    timers.set_timeout_unheld(ctx, callback, 100).expect("schedule");
    // Every id the app could hold, its own timer's included: the unheld
    // timer's id is the same number in a space of its own.
    for id in 1..=app_id + 1 {
      ctx.eval::<(), _>(format!("clearTimeout({id})")).expect("clear");
    }
    assert!(PendingOps::of(ctx).is_idle(), "the unheld timer holds nothing");
    advance_virtual_time(ctx, 99.0);
    assert_eq!(log(ctx), "");
    advance_virtual_time(ctx, 100.0);
    assert_eq!(log(ctx), "unheld");
    advance_virtual_time(ctx, 2000.0);
    assert_eq!(log(ctx), "unheld");
  });
}
