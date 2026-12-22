use crate::renderer::{Point, Rect, Size};

/// The box of a detached box element (`d-rect`, `d-oval`, `d-texture`,
/// `d-shader`), the one rule their build, hit test and bounds share: `x`/`y`
/// default 0, `w`/`h` default the inherited box, and `anchor_x`/`anchor_y`
/// name which point of the box sits on `x`/`y`, as a fraction of the box
/// from its left and top edge (default 0, the top-left corner; any finite
/// number, a point outside the box included). A layout element leaves every
/// field unset: its box is its layout box.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DetachedBox {
  pub x: Option<f32>,
  pub y: Option<f32>,
  pub w: Option<f32>,
  pub h: Option<f32>,
  pub anchor_x: Option<f32>,
  pub anchor_y: Option<f32>,
}

impl DetachedBox {
  /// The box, its `w`/`h` resolved against `fallback` (the inherited box),
  /// its origin moved so the anchor point lands on `x`/`y`.
  pub fn rect(&self, fallback: Size) -> Rect {
    let w = self.w.unwrap_or(fallback.width);
    let h = self.h.unwrap_or(fallback.height);
    let x = self.x.unwrap_or(0.0) - self.anchor_x.unwrap_or(0.0) * w;
    let y = self.y.unwrap_or(0.0) - self.anchor_y.unwrap_or(0.0) * h;
    Rect::new(Point::new(x, y), Size::new(w, h))
  }

  /// Whether no field is set: the box is the frame it inherits, untouched.
  pub fn is_unset(&self) -> bool {
    *self == DetachedBox::default()
  }
}
