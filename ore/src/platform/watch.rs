//! The platform facts the pump must poll (SDL emits no events for them):
//! screen-keyboard visibility/height, hardware-keyboard presence, a
//! touchscreen first seen by its finger, power status, the display
//! refresh rate safety net, and the display facts a display event can
//! change (the touch tuning, the density). One owner: each fact is
//! re-queried on its own cadence and emits an event only on a transition, so
//! consumers see edges instead of level spam. The availability changes
//! (`crate::availability`) and the permission changes (`crate::permission`)
//! are queued by whoever made them and drained here.

use std::time::{Duration, Instant};

use crate::display::{TouchMetrics, DEFAULT_REFRESH_HZ};
use crate::event::PlatformEvent;
use crate::window::Window;

// Power poll cadence.
const POWER_CHECK_PERIOD: Duration = Duration::from_secs(10);
// Refresh-rate safety net cadence: catches a rate change the display event
// might miss (e.g. Android 90 <-> 60Hz without a mode-change event).
const REFRESH_CHECK_PERIOD: Duration = Duration::from_secs(1);

pub(super) struct Watch {
  // Screen-keyboard state; transitions emit KeyboardVisibility so the app
  // side can react (auto-blur on hide, layout adjustments on show).
  keyboard_shown: bool,
  keyboard_height: f32,
  // Android hardware-keyboard hotplug arrives via JNI (a Configuration
  // change), not as an SDL keyboard event, so the pump watches the fact and
  // re-emits InputDevices on change. Elsewhere SDL's own added/removed
  // events cover hotplug and this never transitions.
  physical_keyboard: bool,
  // A touchscreen SDL never listed shows itself by its first finger
  // (`window::note_touch`, at translation), so the pump re-emits
  // InputDevices when that fact first flips, in the wait that saw it.
  touch_seen: bool,
  last_power_check: Instant,
  last_refresh_check: Instant,
  refresh_rate: f32,
  // The display facts as last reported: re-queried on a display event
  // (`check_display`), emitted on change.
  touch_metrics: TouchMetrics,
  points_per_mm: Option<f32>,
  // Android's display scale as last reported: a change of the display size
  // moves it with no SDL event (see window/reported_scale.rs), so the pump
  // watches it and reports the resize and the display facts.
  #[cfg(target_os = "android")]
  display_scale: f32,
}

// Refresh rate in Hz of the window's current display, with a fallback.
fn display_refresh_rate(window: &Window) -> f32 {
  window.refresh_rate().unwrap_or(DEFAULT_REFRESH_HZ)
}

impl Watch {
  pub(super) fn new(window: &Window) -> Self {
    Watch {
      keyboard_shown: false,
      keyboard_height: 0.0,
      physical_keyboard: crate::window::physical_keyboard(),
      touch_seen: crate::window::touch_seen(),
      last_power_check: Instant::now(),
      last_refresh_check: Instant::now(),
      refresh_rate: display_refresh_rate(window),
      touch_metrics: window.touch_metrics(),
      points_per_mm: window.points_per_mm(),
      #[cfg(target_os = "android")]
      display_scale: window.display_scale(),
    }
  }

  // Re-query the display facts a display event can change (the touch
  // tuning follows the display scale, the density the display, its mode
  // and its scale), emitting each on change.
  pub(super) fn check_display(&mut self, window: &Window) -> Vec<PlatformEvent> {
    let mut events = Vec::new();
    let metrics = window.touch_metrics();
    if metrics != self.touch_metrics {
      self.touch_metrics = metrics;
      events.push(PlatformEvent::TouchMetrics { metrics });
    }
    let points_per_mm = window.points_per_mm();
    if points_per_mm != self.points_per_mm {
      self.points_per_mm = points_per_mm;
      events.push(PlatformEvent::DisplayDensity { points_per_mm });
    }
    events
  }

  // One refresh period of the window's display at the rate last read
  // (`DEFAULT_REFRESH_HZ` where the display reports none). The rate is
  // positive (`Window::refresh_rate`); a period too long for a Duration is
  // no bound.
  pub(super) fn refresh_period(&self) -> Duration {
    Duration::try_from_secs_f64(1.0 / f64::from(self.refresh_rate)).unwrap_or(Duration::MAX)
  }

  // Re-query the display mode, emitting on change. The display-event arm
  // and the periodic safety net both funnel here.
  pub(super) fn check_refresh(&mut self, window: &Window) -> Option<PlatformEvent> {
    let hz = display_refresh_rate(window);
    if hz == self.refresh_rate {
      return None;
    }
    self.refresh_rate = hz;
    Some(PlatformEvent::DisplayRefreshRate { hz })
  }

  // One poll per wait; returns the transition events.
  pub(super) fn poll(&mut self, window: &Window) -> Vec<PlatformEvent> {
    let mut events = Vec::new();
    let shown = window.screen_keyboard_shown();
    let scale = window.display_scale();
    #[cfg(target_os = "android")]
    if scale != self.display_scale {
      self.display_scale = scale;
      events.push(PlatformEvent::Resize {
        pixel_size: window.size_in_pixels(),
        display_scale: scale,
        safe_area: window.safe_area(),
      });
      events.extend(self.check_display(window));
    }
    let height = crate::window::keyboard_inset_px() as f32 / scale;
    if shown != self.keyboard_shown || height != self.keyboard_height {
      self.keyboard_shown = shown;
      self.keyboard_height = height;
      events.push(PlatformEvent::KeyboardVisibility { shown, height });
    }
    let physical_keyboard = crate::window::physical_keyboard();
    let touch_seen = crate::window::touch_seen();
    if physical_keyboard != self.physical_keyboard || touch_seen != self.touch_seen {
      self.physical_keyboard = physical_keyboard;
      self.touch_seen = touch_seen;
      events.push(PlatformEvent::InputDevices(crate::window::input_devices()));
    }
    if self.last_power_check.elapsed() >= POWER_CHECK_PERIOD {
      self.last_power_check = Instant::now();
      events.push(PlatformEvent::PowerStatus { info: crate::power::info() });
    }
    if self.last_refresh_check.elapsed() >= REFRESH_CHECK_PERIOD {
      self.last_refresh_check = Instant::now();
      if let Some(e) = self.check_refresh(window) {
        events.push(e);
      }
    }
    events.extend(super::translate_app::drain_facts(Instant::now()).into_iter().map(|(e, _)| e));
    events
  }
}
