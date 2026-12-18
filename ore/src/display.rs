//! The display vocabulary: facts about the display a window is on, as plain
//! data. Read from the platform at the window, a change event comes with
//! the event pump.

/// The refresh rate assumed when the display reports none (or 0 Hz).
pub const DEFAULT_REFRESH_HZ: f32 = 60.0;

/// Orientation of the display the window is on (DisplayOrientation).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Orientation {
  Unknown,
  Landscape,
  LandscapeFlipped,
  Portrait,
  PortraitFlipped,
}

/// A rectangle in integer units (the window's safe area, in logical
/// points): its top-left corner and its size.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Rect {
  pub x: i32,
  pub y: i32,
  pub width: i32,
  pub height: i32,
}

/// The platform's own touch tuning, in logical points (and logical points
/// per second): what its toolkit measures a finger against. A field is
/// None where the platform publishes no such value, and every field is
/// None where it publishes none at all (iOS, the desktops; see
/// `crate::window::Window::touch_metrics`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TouchMetrics {
  /// Travel before a held or tapped finger becomes a move.
  pub tap_slop: Option<f32>,
  /// Travel before a pan or a transform takes the finger.
  pub pan_slop: Option<f32>,
  /// Greatest distance between the two downs of a double tap.
  pub double_tap_slop: Option<f32>,
  /// Least travel from the down to the lift for a swipe.
  pub swipe_min_distance: Option<f32>,
  /// Least finger speed at the lift for a swipe, in points per second.
  pub swipe_min_velocity: Option<f32>,
}
