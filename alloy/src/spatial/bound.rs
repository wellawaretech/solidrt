// What a node is in the index: a local box its matrix carries, or a
// billboard whose box the core derives from the pose. A billboard's quad
// is turned to the camera by a vertex stage that reads the node's world
// position and the LENGTHS of its world x and y columns and nothing else
// of the matrix, so its box is derived from those, in world axes, and
// holds for every facing at once: the cube about the position through
// the quad's farthest corner for a full billboard (a rolled camera turns
// a corner onto a world axis), the upright column the quad sweeps as it
// yaws for a fixed-y one. The frame that carries that box is the
// translation to the position, so a matrix with a collapsed axis still
// poses it exactly.

use super::cull::world_box;
use super::{Box3, Mat4};

/// How a billboard's quad turns to the camera.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BillboardMode {
  /// Both axes follow the view: any right and up.
  Full,
  /// The yaw follows the camera; up is world y.
  FixedY,
}

impl BillboardMode {
  /// "full" or "fixed-y"; None for any other name.
  pub fn from_name(name: &str) -> Option<BillboardMode> {
    match name {
      "full" => Some(BillboardMode::Full),
      "fixed-y" => Some(BillboardMode::FixedY),
      _ => None,
    }
  }

  /// The name `from_name` reads.
  pub fn name(self) -> &'static str {
    match self {
      BillboardMode::Full => "full",
      BillboardMode::FixedY => "fixed-y",
    }
  }
}

/// A quad a vertex stage turns to the camera about the node's world
/// position, sized by the lengths of the node's world x and y columns.
/// `rect` is [x0, y0, x1, y1]: the quad's edges about the position in
/// fractions of those lengths, x to its right, y up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Billboard {
  pub rect: [f64; 4],
  pub mode: BillboardMode,
}

impl Billboard {
  /// Four finite numbers with x0 <= x1 and y0 <= y1, else the error the
  /// caller reports.
  pub(super) fn check(&self) -> Result<(), String> {
    let [x0, y0, x1, y1] = self.rect;
    if !self.rect.iter().all(|v| v.is_finite()) {
      return Err(format!("a billboard rect must be four finite numbers, got [{x0}, {y0}, {x1}, {y1}]"));
    }
    if x0 > x1 || y0 > y1 {
      return Err(format!("a billboard rect needs x0 <= x1 and y0 <= y1, got [{x0}, {y0}, {x1}, {y1}]"));
    }
    Ok(())
  }
}

/// What a node is in the index.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Bound {
  /// A local box, carried by the node's matrix.
  Box(Box3),
  /// A billboard: its box is derived from the pose.
  Billboard(Billboard),
}

impl Bound {
  /// A billboard's box about its position under pose `m` (the translation
  /// to the position carries it): sized by the lengths of `m`'s x and y
  /// columns, what the billboard stage reads.
  fn billboard_box(bb: &Billboard, m: &Mat4) -> Box3 {
    let [x0, y0, x1, y1] = bb.rect;
    let w = (m[0] * m[0] + m[1] * m[1] + m[2] * m[2]).sqrt();
    let h = (m[4] * m[4] + m[5] * m[5] + m[6] * m[6]).sqrt();
    let rx = x0.abs().max(x1.abs()) * w;
    let ry = y0.abs().max(y1.abs()) * h;
    match bb.mode {
      BillboardMode::Full => {
        let r = rx.hypot(ry);
        [-r, -r, -r, r, r, r]
      }
      // A screen-size ceiling shrinks the quad toward the position, so
      // the column reaches the position's height too.
      BillboardMode::FixedY => [-rx, y0.min(0.0) * h, -rx, rx, y1.max(0.0) * h, rx],
    }
  }

  /// The bound under pose `m` as a box and the frame that carries it:
  /// a local box with `m` itself; a billboard's box about the origin
  /// with the translation to `m`'s position.
  pub fn posed(&self, m: &Mat4) -> (Box3, Mat4) {
    match self {
      Bound::Box(b) => (*b, *m),
      Bound::Billboard(bb) => {
        let mut frame = super::math::IDENTITY;
        frame[12] = m[12];
        frame[13] = m[13];
        frame[14] = m[14];
        (Self::billboard_box(bb, m), frame)
      }
    }
  }

  /// The world-axis box of the bound under pose `m`, what `posed` carried
  /// through its frame gives, without the frame: a local box through `m`,
  /// a billboard's box shifted to `m`'s position (its frame is a
  /// translation, so no matrix product). The per-flush form, for the
  /// walk's box and the index leaf.
  #[inline]
  pub fn posed_world_box(&self, m: &Mat4) -> Box3 {
    match self {
      Bound::Box(b) => world_box(b, m),
      Bound::Billboard(bb) => {
        let b = Self::billboard_box(bb, m);
        [b[0] + m[12], b[1] + m[13], b[2] + m[14], b[3] + m[12], b[4] + m[13], b[5] + m[14]]
      }
    }
  }
}

/// Whether a node's own scale `own` (its local scale, the sprite's own
/// width and height on x and y) has a zero axis: the node is collapsed by
/// its own size, and `clamp_side` answers 0 without dividing by it.
fn own_collapsed(own: [f64; 3]) -> bool {
  own[0] == 0.0 || own[1] == 0.0
}

/// The CLAMP SIDE of a node under its matrix `m`, world units: what a
/// screen-size floor or ceiling measures a sprite or billboard by. It is
/// the node's own smaller side, `min(|own.x|, |own.y|)`, times how far its
/// frame stretches it at most: the largest singular value of its x and y
/// columns with the own scale divided out (`u = col0 / |own.x|`, `v =
/// col1 / |own.y|`, 3-vectors). A uniform frame (a zoom, a group's uniform
/// scale) stretches by its scale, so the side is the smaller drawn side as
/// before; a per-axis frame counts as its larger axis, so a squash or a
/// flip through 0 never grows the side, and the side does not change as a
/// child turns under a per-axis frame (the literal larger of `|u|` and
/// `|v|` would, by up to sqrt(2)). The node's own size going to 0 takes
/// the side to 0 (`own_collapsed`). `m` is the matrix whose own scale is
/// `own`: a world matrix, or one in a record's frame.
pub fn clamp_side(m: &Mat4, own: [f64; 3]) -> f64 {
  if own_collapsed(own) {
    return 0.0;
  }
  let (ox, oy) = (own[0].abs(), own[1].abs());
  let u = [m[0] / ox, m[1] / ox, m[2] / ox];
  let v = [m[4] / oy, m[5] / oy, m[6] / oy];
  let uu = u[0] * u[0] + u[1] * u[1] + u[2] * u[2];
  let vv = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
  let uv = u[0] * v[0] + u[1] * v[1] + u[2] * v[2];
  let stretch = ((uu + vv + ((uu - vv) * (uu - vv) + 4.0 * uv * uv).sqrt()) / 2.0).sqrt();
  ox.min(oy) * stretch
}
