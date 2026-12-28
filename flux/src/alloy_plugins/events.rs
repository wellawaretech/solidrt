use alloy::AlloyEvent;
use ore::display::Orientation;
use ore::input::Modifiers;
use ore::power::PowerState;
use ore::theme::SystemTheme;
use rquickjs::{Array, Function, Null, Object};

use crate::plugins::marshal::{define_element, define_field};
use crate::{emit_event, emit_sticky, has_listeners, ExecHandle};

/// Marshal the engine-agnostic window / keyboard / device events into the JS
/// event bus, including the sticky window facts (resize, refresh rate, theme,
/// input devices, orientation) whose latest value the bus caches for replay to
/// late subscribers. The translation is pure flux marshalling. Returns true if
/// `event` was one of them (and was queued for emit on `exec`); false for
/// events the runner still owns (pointer dispatch, frame pacing). Any
/// non-marshalling bookkeeping the runner needs (e.g. the modifier state read
/// by pointer dispatch, the pacing clock's refresh rate) stays on its side.
/// The match is exhaustive on purpose: a new `AlloyEvent` variant does not
/// compile until it is marshalled here or listed as runner-owned.
/// `time_stamp_ms` is the runner's input time for this event, in
/// milliseconds (see `input::dispatch`): the `timeStamp` of the input
/// events among these (keys, gamepad state).
pub fn forward(exec: &ExecHandle, event: &AlloyEvent, time_stamp_ms: f64) -> bool {
  match event {
    AlloyEvent::WindowFocus => emit_named(exec, "windowFocus"),
    AlloyEvent::WindowBlur => emit_named(exec, "windowBlur"),
    // A link handed to the running app from outside, raw. Not sticky: a
    // late subscriber must not receive a link that was meant for whoever
    // was listening when it arrived (the launch link is the sticky fact).
    AlloyEvent::Link { link } => {
      let link = link.clone();
      exec.exec(move |ctx| {
        let obj = Object::new(ctx.clone()).expect("create object");
        define_field(&obj, "link", link).expect("set link");
        emit_event(&ctx, "link", obj);
      });
    }
    AlloyEvent::Resize { size, safe_area, display_scale } => {
      let (size, safe_area, display_scale) = (*size, *safe_area, *display_scale);
      exec.exec(move |ctx| {
        // All four are insets: distance from the corresponding window edge, like
        // CSS env(safe-area-inset-*). safe_area is a rect in absolute coords, so
        // the far edges become (window extent - far edge).
        let sa = Object::new(ctx.clone()).expect("create safeArea");
        define_field(&sa, "top", safe_area.origin.y).expect("set top");
        define_field(&sa, "left", safe_area.origin.x).expect("set left");
        define_field(&sa, "right", size.width as f32 - (safe_area.origin.x + safe_area.size.width)).expect("set right");
        define_field(&sa, "bottom", size.height as f32 - (safe_area.origin.y + safe_area.size.height))
          .expect("set bottom");
        let obj = Object::new(ctx.clone()).expect("create object");
        define_field(&obj, "width", size.width).expect("set width");
        define_field(&obj, "height", size.height).expect("set height");
        define_field(&obj, "safeArea", sa).expect("set safeArea");
        define_field(&obj, "displayScale", display_scale).expect("set displayScale");
        emit_sticky(&ctx, "resize", obj);
      });
    }
    AlloyEvent::DisplayRefreshRate { hz } => {
      let hz = *hz;
      exec.exec(move |ctx| {
        let obj = Object::new(ctx.clone()).expect("create object");
        define_field(&obj, "hz", hz).expect("set hz");
        emit_sticky(&ctx, "displayRefreshRate", obj);
      });
    }
    // The platform's touch tuning: `metrics` holds only the fields it
    // publishes, and is null where it publishes none (core's fallback).
    AlloyEvent::TouchMetrics { metrics } => {
      let metrics = *metrics;
      exec.exec(move |ctx| {
        let fields = [
          ("tapSlop", metrics.tap_slop),
          ("panSlop", metrics.pan_slop),
          ("doubleTapSlop", metrics.double_tap_slop),
          ("swipeMinDistance", metrics.swipe_min_distance),
          ("swipeMinVelocity", metrics.swipe_min_velocity),
        ];
        let obj = Object::new(ctx.clone()).expect("create object");
        if fields.iter().any(|(_, v)| v.is_some()) {
          let published = Object::new(ctx.clone()).expect("create metrics");
          for (name, value) in fields {
            if let Some(v) = value {
              define_field(&published, name, v).expect("set touch metric");
            }
          }
          define_field(&obj, "metrics", published).expect("set metrics");
        } else {
          define_field(&obj, "metrics", Null).expect("set metrics null");
        }
        emit_sticky(&ctx, "touchMetrics", obj);
      });
    }
    AlloyEvent::DisplayDensity { points_per_mm } => {
      let points_per_mm = *points_per_mm;
      exec.exec(move |ctx| {
        let obj = Object::new(ctx.clone()).expect("create object");
        match points_per_mm {
          Some(v) => define_field(&obj, "pointsPerMm", v).expect("set pointsPerMm"),
          None => define_field(&obj, "pointsPerMm", Null).expect("set pointsPerMm null"),
        }
        emit_sticky(&ctx, "displayDensity", obj);
      });
    }
    AlloyEvent::SystemTheme { theme } => {
      let name = match theme {
        SystemTheme::Dark => "dark",
        SystemTheme::Light => "light",
        SystemTheme::Unknown => "unknown",
      };
      exec.exec(move |ctx| {
        let obj = Object::new(ctx.clone()).expect("create object");
        define_field(&obj, "theme", name).expect("set theme");
        emit_sticky(&ctx, "systemTheme", obj);
      });
    }
    AlloyEvent::InputDevices { keyboard, mouse, touch, screen_keyboard } => {
      let (keyboard, mouse, touch, screen_keyboard) = (*keyboard, *mouse, *touch, *screen_keyboard);
      exec.exec(move |ctx| {
        let obj = Object::new(ctx.clone()).expect("create object");
        define_field(&obj, "keyboard", keyboard).expect("set keyboard");
        define_field(&obj, "mouse", mouse).expect("set mouse");
        define_field(&obj, "touch", touch).expect("set touch");
        define_field(&obj, "screenKeyboard", screen_keyboard).expect("set screenKeyboard");
        emit_sticky(&ctx, "inputDevices", obj);
      });
    }
    AlloyEvent::DisplayOrientation { orientation } => {
      let name = match orientation {
        Orientation::Portrait => "portrait",
        Orientation::PortraitFlipped => "portraitFlipped",
        Orientation::Landscape => "landscape",
        Orientation::LandscapeFlipped => "landscapeFlipped",
        Orientation::Unknown => "unknown",
      };
      exec.exec(move |ctx| {
        let obj = Object::new(ctx.clone()).expect("create object");
        define_field(&obj, "orientation", name).expect("set orientation");
        emit_sticky(&ctx, "displayOrientation", obj);
      });
    }
    // The user's back intent (Android back button/gesture, the desktop
    // chord), window-level: it has no hit position or target node. Core owns
    // the default action (exit() when no handler prevented it); the runner
    // arms the unresponsive-engine watchdog on its side.
    AlloyEvent::Back => emit_named(exec, "back"),
    // App/window visibility, sticky like the other window facts. Same-state
    // repeats are legitimate (the platform reports one transition through
    // several paths); core's env signal dedupes for reactive consumers.
    AlloyEvent::Visibility { visible } => {
      let state = if *visible { "visible" } else { "hidden" };
      exec.exec(move |ctx| {
        let obj = Object::new(ctx.clone()).expect("create object");
        define_field(&obj, "state", state).expect("set state");
        emit_sticky(&ctx, "visibility", obj);
      });
    }
    // Pointer lock (relative mouse mode) as applied by the platform loop.
    // Sticky: a reload's init events replay the surviving lock state.
    AlloyEvent::PointerLock { locked } => {
      let locked = *locked;
      exec.exec(move |ctx| {
        let obj = Object::new(ctx.clone()).expect("create object");
        define_field(&obj, "locked", locked).expect("set locked");
        emit_sticky(&ctx, "pointerLock", obj);
      });
    }
    // The cadence-hold policy in force and the hold, whenever either changes.
    // Sticky: a reload's init events replay the state, and a late reader
    // sees it.
    AlloyEvent::CadenceHold { policy, hold } => {
      let (policy, hold) = (*policy, *hold);
      exec.exec(move |ctx| {
        let obj = Object::new(ctx.clone()).expect("create object");
        match policy {
          alloy::CadenceHold::Off => define_field(&obj, "policy", "off"),
          alloy::CadenceHold::Auto { .. } => define_field(&obj, "policy", "auto"),
          alloy::CadenceHold::Fixed(k) => define_field(&obj, "policy", k),
        }
        .expect("set policy");
        define_field(&obj, "hold", hold).expect("set hold");
        emit_sticky(&ctx, "cadenceHold", obj);
      });
    }
    AlloyEvent::Key { down, key, code, modifiers, repeat } => {
      emit_key(exec, if *down { "keydown" } else { "keyup" }, key.clone(), code, *modifiers, *repeat, time_stamp_ms)
    }
    AlloyEvent::TextInput { text } => {
      let text = text.clone();
      exec.exec(move |ctx| {
        let obj = Object::new(ctx.clone()).expect("create object");
        define_field(&obj, "text", text).expect("set text");
        emit_event(&ctx, "textInput", obj);
      });
    }
    AlloyEvent::KeyboardVisibility { shown, height } => {
      let (shown, height) = (*shown, *height);
      exec.exec(move |ctx| {
        let obj = Object::new(ctx.clone()).expect("create object");
        define_field(&obj, "shown", shown).expect("set shown");
        define_field(&obj, "height", height).expect("set height");
        emit_event(&ctx, "keyboardVisibility", obj);
      });
    }
    AlloyEvent::CameraDeviceChange { added } => {
      let added = *added;
      exec.exec(move |ctx| {
        let obj = Object::new(ctx.clone()).expect("create object");
        define_field(&obj, "added", added).expect("set added");
        emit_event(&ctx, "cameraDeviceChange", obj);
      });
    }
    AlloyEvent::Gamepads { pads } => {
      let pads = pads.clone();
      exec.exec(move |ctx| {
        // Sticky like the other device facts: a subscriber arriving after the
        // last change still sees the current pad state. `pads` is slot-stable:
        // a pad keeps its index while connected, disconnects become null.
        let arr = Array::new(ctx.clone()).expect("create pads array");
        for (i, pad) in pads.iter().enumerate() {
          match pad {
            Some(p) => {
              let buttons = Array::new(ctx.clone()).expect("create buttons");
              for (j, b) in p.buttons.iter().enumerate() {
                define_element(&buttons, j, *b).expect("set button");
              }
              let axes = Object::new(ctx.clone()).expect("create axes");
              for (name, value) in &p.axes {
                define_field(&axes, *name, *value).expect("set axis");
              }
              let obj = Object::new(ctx.clone()).expect("create pad");
              define_field(&obj, "id", p.id).expect("set id");
              define_field(&obj, "name", p.name.clone()).expect("set name");
              define_field(&obj, "buttons", buttons).expect("set buttons");
              define_field(&obj, "axes", axes).expect("set axes");
              define_field(&obj, "mapped", p.mapped).expect("set mapped");
              define_element(&arr, i, obj).expect("set pad");
            }
            None => define_element(&arr, i, Null).expect("set pad null"),
          }
        }
        let obj = Object::new(ctx.clone()).expect("create object");
        define_field(&obj, "pads", arr).expect("set pads");
        define_field(&obj, "timeStamp", time_stamp_ms).expect("set timeStamp");
        emit_sticky(&ctx, "gamepads", obj);
      });
    }
    AlloyEvent::PowerStatus { info } => {
      let state = match info.state {
        PowerState::OnBattery => "onBattery",
        PowerState::Charging => "charging",
        PowerState::Charged => "charged",
        PowerState::NoBattery => "noBattery",
        PowerState::Unknown => "unknown",
      };
      let percent = info.percent;
      exec.exec(move |ctx| {
        let obj = Object::new(ctx.clone()).expect("create object");
        define_field(&obj, "state", state).expect("set state");
        match percent {
          Some(p) => define_field(&obj, "percent", p).expect("set percent"),
          None => define_field(&obj, "percent", Null).expect("set percent null"),
        }
        emit_event(&ctx, "powerStatus", obj);
      });
    }
    // The GL context was lost and the engine rebuilt every GPU resource on
    // a fresh one: the UI side swaps its handles (super::restore_context),
    // then the app hears which content it has to re-supply. Not sticky: a
    // late subscriber has nothing to restore.
    AlloyEvent::ContextRestored { handles, paint_shaders, lost, guilty, losses } => {
      let handles = handles.clone();
      let paint_shaders = paint_shaders.clone();
      let mut lost = lost.clone();
      let (guilty, losses) = (*guilty, *losses as f64);
      exec.exec(move |ctx| {
        super::restore_context(&ctx, handles, paint_shaders, &mut lost);
        let obj = Object::new(ctx.clone()).expect("create object");
        define_field(&obj, "textures", id_array(&ctx, &lost.textures)).expect("set textures");
        define_field(&obj, "buffers", id_array(&ctx, &lost.buffers)).expect("set buffers");
        define_field(&obj, "targets", id_array(&ctx, &lost.targets)).expect("set targets");
        define_field(&obj, "guilty", guilty).expect("set guilty");
        define_field(&obj, "losses", losses).expect("set losses");
        emit_event(&ctx, "contextRestored", obj);
      });
    }
    // A facility's availability changed: re-emit the whole snapshot (ore's
    // states, this engine's overrides applied), so the sticky payload is
    // always the full map.
    AlloyEvent::Availability { .. } => {
      exec.exec(move |ctx| crate::availability::emit(&ctx).expect("emit the availability snapshot"));
    }
    // A permission's state changed: re-emit the whole map (ore's states,
    // this engine's overrides applied), as for availability.
    AlloyEvent::Permission { .. } => {
      exec.exec(move |ctx| crate::permission::emit(&ctx).expect("emit the permission map"));
    }
    // Runner-owned: pointer dispatch is hit testing, not marshalling; the
    // frame signals, Quit and Exposed are the run loop's own (see lattice's
    // event loop). No wildcard - a new variant must be placed above or here.
    AlloyEvent::PointerMove { .. }
    | AlloyEvent::PointerDown { .. }
    | AlloyEvent::PointerUp { .. }
    | AlloyEvent::PointerCancel { .. }
    | AlloyEvent::Wheel { .. }
    | AlloyEvent::FrameRendered { .. }
    | AlloyEvent::Tick { .. }
    | AlloyEvent::Quit
    | AlloyEvent::Suspend { .. }
    | AlloyEvent::FramePlacement
    | AlloyEvent::Exposed => return false,
  }
  true
}

/// The launch fact, sticky: how this process came to run. `restored` means
/// the system recreated the app from a session it ended on its own (a
/// suspended app reclaimed in the background); otherwise the launch is fresh
/// (first start, or after exit()/close ended the previous instance). Emitted
/// once per engine by the runner; core exposes it as `env.launch`.
pub fn emit_launch(exec: &ExecHandle, restored: bool) {
  let state = if restored { "restored" } else { "fresh" };
  exec.exec(move |ctx| {
    let obj = Object::new(ctx.clone()).expect("create object");
    define_field(&obj, "state", state).expect("set state");
    emit_sticky(&ctx, "launch", obj);
  });
}

/// The launch link, sticky: the link the process was started with, raw, or
/// null when it was started without one (the usual case). Emitted once per
/// engine by the runner next to the launch fact; core exposes it as
/// `env.launchLink`. Untrusted input: what it means is the app's to decide.
pub fn emit_launch_link(exec: &ExecHandle, link: Option<String>) {
  exec.exec(move |ctx| {
    let obj = Object::new(ctx.clone()).expect("create object");
    match link {
      Some(link) => define_field(&obj, "link", link).expect("set link"),
      None => define_field(&obj, "link", Null).expect("set link"),
    }
    emit_sticky(&ctx, "launchLink", obj);
  });
}

/// Emit a lifecycle hook event (`suspend`, `quit`): the event object carries
/// a `done()` function the JS side calls once every handler's promise has
/// settled, which runs `done` on the JS thread. With no listener for the
/// event, `done` runs right away: an app that registered no handler must not
/// hold the platform for the runner's deadline. The runner owns the deadline
/// and whatever the platform needs held open meanwhile; this is only the
/// marshalling of "tell the app, hear back once".
pub fn emit_hook(exec: &ExecHandle, name: &'static str, done: Box<dyn FnOnce() + Send>) {
  exec.exec(move |ctx| {
    if !has_listeners(&ctx, name) {
      done();
      return;
    }
    // Call-once: a second `done()` from JS is ignored rather than a double
    // completion.
    let done = std::cell::RefCell::new(Some(done));
    let done_fn = Function::new(ctx.clone(), move || {
      if let Some(done) = done.borrow_mut().take() {
        done();
      }
    })
    .expect("create done function");
    let obj = Object::new(ctx.clone()).expect("create object");
    define_field(&obj, "done", done_fn).expect("set done");
    emit_event(&ctx, name, obj);
  });
}

fn emit_named(exec: &ExecHandle, name: &'static str) {
  exec.exec(move |ctx| {
    let obj = Object::new(ctx.clone()).expect("create object");
    emit_event(&ctx, name, obj);
  });
}

fn emit_key(
  exec: &ExecHandle,
  name: &'static str,
  key: String,
  code: &'static str,
  modifiers: Modifiers,
  repeat: bool,
  time_stamp_ms: f64,
) {
  exec.exec(move |ctx| {
    let obj = Object::new(ctx.clone()).expect("create object");
    define_field(&obj, "key", key).expect("set key");
    define_field(&obj, "code", code).expect("set code");
    define_field(&obj, "repeat", repeat).expect("set repeat");
    define_field(&obj, "shiftKey", modifiers.shift).expect("set shiftKey");
    define_field(&obj, "ctrlKey", modifiers.ctrl).expect("set ctrlKey");
    define_field(&obj, "altKey", modifiers.alt).expect("set altKey");
    define_field(&obj, "metaKey", modifiers.meta).expect("set metaKey");
    define_field(&obj, "timeStamp", time_stamp_ms).expect("set timeStamp");
    emit_event(&ctx, name, obj);
  });
}

/// Registry ids as a JS array of numbers.
fn id_array<'js>(ctx: &rquickjs::Ctx<'js>, ids: &[u64]) -> Array<'js> {
  let arr = Array::new(ctx.clone()).expect("create id array");
  for (i, id) in ids.iter().enumerate() {
    define_element(&arr, i, *id as f64).expect("set id");
  }
  arr
}
