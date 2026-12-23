// Column-major 4x4 math, the exact formulas the 3d package's math.ts uses
// (compose / multiply / normalMatrix), so a matrix computed here equals
// one computed in JS bit for bit.

use super::{Mat4, Mat4f};

pub const IDENTITY: Mat4 = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

/// Translation * rotation (unit quaternion, xyzw) * scale.
pub fn compose(position: [f64; 3], rotation: [f64; 4], scale: [f64; 3]) -> Mat4 {
  let [x, y, z, w] = rotation;
  let (x2, y2, z2) = (x + x, y + y, z + z);
  let (xx, xy, xz) = (x * x2, x * y2, x * z2);
  let (yy, yz, zz) = (y * y2, y * z2, z * z2);
  let (wx, wy, wz) = (w * x2, w * y2, w * z2);
  let [sx, sy, sz] = scale;
  [
    (1.0 - (yy + zz)) * sx,
    (xy + wz) * sx,
    (xz - wy) * sx,
    0.0,
    (xy - wz) * sy,
    (1.0 - (xx + zz)) * sy,
    (yz + wx) * sy,
    0.0,
    (xz + wy) * sz,
    (yz - wx) * sz,
    (1.0 - (xx + yy)) * sz,
    0.0,
    position[0],
    position[1],
    position[2],
    1.0,
  ]
}

/// a * b (column vectors: b applies first).
pub fn multiply(a: Mat4, b: Mat4) -> Mat4 {
  let mut out = [0.0; 16];
  for col in 0..4 {
    let (b0, b1, b2, b3) = (b[col * 4], b[col * 4 + 1], b[col * 4 + 2], b[col * 4 + 3]);
    for row in 0..4 {
      out[col * 4 + row] = b0 * a[row] + b1 * a[4 + row] + b2 * a[8 + row] + b3 * a[12 + row];
    }
  }
  out
}

/// Inverse-transpose of the upper 3x3 packed into a mat4 (shaders take
/// `mat3(uNormal)`); a degenerate input yields the raw cofactors, not NaNs.
pub fn normal_matrix(m: &Mat4) -> Mat4 {
  let (a, b, c) = (m[0], m[4], m[8]);
  let (d, e, f) = (m[1], m[5], m[9]);
  let (g, h, i) = (m[2], m[6], m[10]);
  let c00 = e * i - f * h;
  let c01 = f * g - d * i;
  let c02 = d * h - e * g;
  let det = a * c00 + b * c01 + c * c02;
  let s = 1.0 / if det == 0.0 { 1.0 } else { det };
  [
    c00 * s,
    (c * h - b * i) * s,
    (b * f - c * e) * s,
    0.0,
    c01 * s,
    (a * i - c * g) * s,
    (c * d - a * f) * s,
    0.0,
    c02 * s,
    (b * g - a * h) * s,
    (a * e - b * d) * s,
    0.0,
    0.0,
    0.0,
    0.0,
    1.0,
  ]
}

/// Invert an AFFINE matrix (bottom row 0,0,0,1): the upper 3x3 by
/// cofactors, the translation pulled back through it. A degenerate input
/// yields the raw cofactors instead of NaNs, like `normal_matrix`: for a
/// caller that must always have a matrix and tests nothing by it (an
/// instance or palette anchor's frame, the IK and spring solvers), where a
/// collapsed axis gives finite values, not NaNs that would spread through
/// every record and pose. A query that carries its input into a node's
/// frame uses `inverse_affine`.
pub fn invert_affine(m: &Mat4) -> Mat4 {
  let det = affine_det(m);
  affine_inverse_scaled(m, 1.0 / if det == 0.0 { 1.0 } else { det })
}

/// How small a determinant may be, as a fraction of the product of the
/// axis lengths it is made of, and still count as zero: the matrix covers
/// no volume (a 3x3) or no area (a plane's 2x2). It tunes rounding, not
/// design: a world matrix composed through a turned frame above a scale of
/// 0 leaves a determinant of float noise, about 1e-16 of the product
/// (measured: at most 1.1e-16 over the 80 turned collapsed frames of
/// `a_collapsed_frame_is_singular_through_any_turn`), while an honest
/// scale `s` on one axis keeps the ratio at `s` or above (a scale of 1e-6
/// keeps 2e-6 there). 1e-10 sits six decades above the noise, so a chain
/// of compositions stays well under it, and four below 1e-6, far below
/// any scale an app animates through on purpose. A zero-length axis is singular
/// with no division. `pointInPlacedBox` in `@solidrt/2d` (pick.ts,
/// SINGULAR_RATIO) tests the same rule with the same value.
pub const SINGULAR_RATIO: f64 = 1e-10;

/// Whether `det`, made of axes whose lengths multiply to `lengths`,
/// counts as zero (`SINGULAR_RATIO`); a non-finite one does too. For a
/// caller that has the lengths at hand.
pub fn singular_by(det: f64, lengths: f64) -> bool {
  !det.is_finite() || det.abs() <= SINGULAR_RATIO * lengths
}

/// Whether an affine matrix's upper 3x3 covers no volume (`SINGULAR_RATIO`
/// against its three column lengths): what `inverse_affine` refuses.
pub fn affine_singular(m: &Mat4) -> bool {
  let len = |k: usize| (m[k] * m[k] + m[k + 1] * m[k + 1] + m[k + 2] * m[k + 2]).sqrt();
  singular_by(affine_det(m), len(0) * len(4) * len(8))
}

/// Whether a matrix's plane 2x2 (the x and y columns' x and y) covers no
/// area (`SINGULAR_RATIO` against the two columns' plane lengths): a 2d
/// pose that draws nothing, the rule of a Pose2D record's collapse, which
/// the staging applies through `singular_by` with the lengths it already
/// has (tests check this form).
#[cfg(test)]
pub fn plane_singular(m: &Mat4) -> bool {
  let len = |k: usize| (m[k] * m[k] + m[k + 1] * m[k + 1]).sqrt();
  singular_by(m[0] * m[5] - m[1] * m[4], len(0) * len(4))
}

/// The inverse of an affine matrix; None when it covers no volume
/// (`affine_singular`: a collapsed axis, its own or an ancestor's, through
/// any turn) or its determinant is not finite: what a query uses, so a
/// node with no inverse is a miss. `invert_affine` is for a caller that
/// must always have a matrix and tests nothing by it.
pub fn inverse_affine(m: &Mat4) -> Option<Mat4> {
  if affine_singular(m) {
    return None;
  }
  Some(affine_inverse_scaled(m, 1.0 / affine_det(m)))
}

/// The determinant of an affine matrix's upper 3x3.
fn affine_det(m: &Mat4) -> f64 {
  let (a, b, c) = (m[0], m[4], m[8]);
  let (d, e, f) = (m[1], m[5], m[9]);
  let (g, h, i) = (m[2], m[6], m[10]);
  a * (e * i - f * h) + b * (f * g - d * i) + c * (d * h - e * g)
}

/// The cofactor inverse of an affine matrix with the cofactors scaled by
/// `s` (1 / det for the true inverse).
fn affine_inverse_scaled(m: &Mat4, s: f64) -> Mat4 {
  let (a, b, c) = (m[0], m[4], m[8]);
  let (d, e, f) = (m[1], m[5], m[9]);
  let (g, h, i) = (m[2], m[6], m[10]);
  let (tx, ty, tz) = (m[12], m[13], m[14]);
  let c00 = e * i - f * h;
  let c01 = f * g - d * i;
  let c02 = d * h - e * g;
  let (r00, r01, r02) = (c00 * s, (c * h - b * i) * s, (b * f - c * e) * s);
  let (r10, r11, r12) = (c01 * s, (a * i - c * g) * s, (c * d - a * f) * s);
  let (r20, r21, r22) = (c02 * s, (b * g - a * h) * s, (a * e - b * d) * s);
  [
    r00,
    r10,
    r20,
    0.0,
    r01,
    r11,
    r21,
    0.0,
    r02,
    r12,
    r22,
    0.0,
    -(r00 * tx + r01 * ty + r02 * tz),
    -(r10 * tx + r11 * ty + r12 * tz),
    -(r20 * tx + r21 * ty + r22 * tz),
    1.0,
  ]
}

/// Invert a GENERAL matrix (a projection's bottom row included), by the
/// adjugate; None when singular. The affine fast path above is for the
/// node transforms; this is for a view-projection, whose inverse carries
/// clip corners back to world points.
pub fn invert(m: &Mat4) -> Option<Mat4> {
  let mut inv = [0.0f64; 16];
  inv[0] =
    m[5] * m[10] * m[15] - m[5] * m[11] * m[14] - m[9] * m[6] * m[15] + m[9] * m[7] * m[14] + m[13] * m[6] * m[11]
      - m[13] * m[7] * m[10];
  inv[4] =
    -m[4] * m[10] * m[15] + m[4] * m[11] * m[14] + m[8] * m[6] * m[15] - m[8] * m[7] * m[14] - m[12] * m[6] * m[11]
      + m[12] * m[7] * m[10];
  inv[8] =
    m[4] * m[9] * m[15] - m[4] * m[11] * m[13] - m[8] * m[5] * m[15] + m[8] * m[7] * m[13] + m[12] * m[5] * m[11]
      - m[12] * m[7] * m[9];
  inv[12] =
    -m[4] * m[9] * m[14] + m[4] * m[10] * m[13] + m[8] * m[5] * m[14] - m[8] * m[6] * m[13] - m[12] * m[5] * m[10]
      + m[12] * m[6] * m[9];
  inv[1] =
    -m[1] * m[10] * m[15] + m[1] * m[11] * m[14] + m[9] * m[2] * m[15] - m[9] * m[3] * m[14] - m[13] * m[2] * m[11]
      + m[13] * m[3] * m[10];
  inv[5] =
    m[0] * m[10] * m[15] - m[0] * m[11] * m[14] - m[8] * m[2] * m[15] + m[8] * m[3] * m[14] + m[12] * m[2] * m[11]
      - m[12] * m[3] * m[10];
  inv[9] =
    -m[0] * m[9] * m[15] + m[0] * m[11] * m[13] + m[8] * m[1] * m[15] - m[8] * m[3] * m[13] - m[12] * m[1] * m[11]
      + m[12] * m[3] * m[9];
  inv[13] =
    m[0] * m[9] * m[14] - m[0] * m[10] * m[13] - m[8] * m[1] * m[14] + m[8] * m[2] * m[13] + m[12] * m[1] * m[10]
      - m[12] * m[2] * m[9];
  inv[2] = m[1] * m[6] * m[15] - m[1] * m[7] * m[14] - m[5] * m[2] * m[15] + m[5] * m[3] * m[14] + m[13] * m[2] * m[7]
    - m[13] * m[3] * m[6];
  inv[6] = -m[0] * m[6] * m[15] + m[0] * m[7] * m[14] + m[4] * m[2] * m[15] - m[4] * m[3] * m[14] - m[12] * m[2] * m[7]
    + m[12] * m[3] * m[6];
  inv[10] = m[0] * m[5] * m[15] - m[0] * m[7] * m[13] - m[4] * m[1] * m[15] + m[4] * m[3] * m[13] + m[12] * m[1] * m[7]
    - m[12] * m[3] * m[5];
  inv[14] =
    -m[0] * m[5] * m[14] + m[0] * m[6] * m[13] + m[4] * m[1] * m[14] - m[4] * m[2] * m[13] - m[12] * m[1] * m[6]
      + m[12] * m[2] * m[5];
  inv[3] = -m[1] * m[6] * m[11] + m[1] * m[7] * m[10] + m[5] * m[2] * m[11] - m[5] * m[3] * m[10] - m[9] * m[2] * m[7]
    + m[9] * m[3] * m[6];
  inv[7] = m[0] * m[6] * m[11] - m[0] * m[7] * m[10] - m[4] * m[2] * m[11] + m[4] * m[3] * m[10] + m[8] * m[2] * m[7]
    - m[8] * m[3] * m[6];
  inv[11] = -m[0] * m[5] * m[11] + m[0] * m[7] * m[9] + m[4] * m[1] * m[11] - m[4] * m[3] * m[9] - m[8] * m[1] * m[7]
    + m[8] * m[3] * m[5];
  inv[15] = m[0] * m[5] * m[10] - m[0] * m[6] * m[9] - m[4] * m[1] * m[10] + m[4] * m[2] * m[9] + m[8] * m[1] * m[6]
    - m[8] * m[2] * m[5];
  let det = m[0] * inv[0] + m[1] * inv[4] + m[2] * inv[8] + m[3] * inv[12];
  if det == 0.0 || !det.is_finite() {
    return None;
  }
  for v in inv.iter_mut() {
    *v /= det;
  }
  Some(inv)
}

/// The arena's f64 matrix narrowed to the GPU's f32: what a sink uploads.
/// A translation is relative to a reference by the time it gets here (a
/// target's origin, a buffer's anchor), so the narrowing drops nothing a
/// vertex stage could keep.
pub fn narrow(m: &Mat4) -> Mat4f {
  let mut out = [0.0f32; 16];
  for (o, v) in out.iter_mut().zip(m.iter()) {
    *o = *v as f32;
  }
  out
}

/// `m` with its translation taken relative to `origin`, still f64: the
/// matrix of the same placement over a world whose zero is `origin`.
pub fn shifted(m: &Mat4, origin: [f64; 3]) -> Mat4 {
  let mut out = *m;
  out[12] -= origin[0];
  out[13] -= origin[1];
  out[14] -= origin[2];
  out
}

/// `m` relative to `origin` and narrowed: what a draw sink uploads for a
/// target whose render origin is `origin`. The subtraction happens in f64,
/// so the f32 the GPU gets is exact to its own precision however far out
/// the placement lies.
pub fn relative(m: &Mat4, origin: [f64; 3]) -> Mat4f {
  narrow(&shifted(m, origin))
}

/// A world-to-camera view re-based on `origin`: the same camera's view of
/// points given relative to `origin` (`view * T(origin)`, so a relative
/// point maps where its absolute one did).
pub fn relative_view(view: &Mat4, origin: [f64; 3]) -> Mat4 {
  let t = transform_vector(view, origin);
  let mut out = *view;
  out[12] += t[0];
  out[13] += t[1];
  out[14] += t[2];
  out
}

/// m * [v, 1].
pub fn transform_point(m: &Mat4, v: [f64; 3]) -> [f64; 3] {
  [
    m[0] * v[0] + m[4] * v[1] + m[8] * v[2] + m[12],
    m[1] * v[0] + m[5] * v[1] + m[9] * v[2] + m[13],
    m[2] * v[0] + m[6] * v[1] + m[10] * v[2] + m[14],
  ]
}

/// m * [v, 0] (the upper 3x3 only).
pub fn transform_vector(m: &Mat4, v: [f64; 3]) -> [f64; 3] {
  [
    m[0] * v[0] + m[4] * v[1] + m[8] * v[2],
    m[1] * v[0] + m[5] * v[1] + m[9] * v[2],
    m[2] * v[0] + m[6] * v[1] + m[10] * v[2],
  ]
}

/// Rotate `v` by the unit quaternion `q` ([x, y, z, w]).
pub fn rotate_vector(q: [f64; 4], v: [f64; 3]) -> [f64; 3] {
  // v' = v + 2 * cross(q.xyz, cross(q.xyz, v) + q.w * v)
  let (qx, qy, qz, qw) = (q[0], q[1], q[2], q[3]);
  let tx = 2.0 * (qy * v[2] - qz * v[1]);
  let ty = 2.0 * (qz * v[0] - qx * v[2]);
  let tz = 2.0 * (qx * v[1] - qy * v[0]);
  [v[0] + qw * tx + (qy * tz - qz * ty), v[1] + qw * ty + (qz * tx - qx * tz), v[2] + qw * tz + (qx * ty - qy * tx)]
}
