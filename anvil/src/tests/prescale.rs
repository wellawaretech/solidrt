// A mask-blurred op drawn prescaled (renderer/walk.rs `masked`,
// `open_layer`, `close_layer`): a blur that would halve its content L times
// draws the op straight into a grid of device pixels over 2^L instead, its
// layer's `drawn` in that grid, its `rect` the device footprint, its blur
// the device blur over 2^L, and its composite's rows mapping the footprint
// onto the grid; the prescale capped by the op's narrowest device feature
// and refused for an image source; the grid clip kept fractional; an
// the cap under a rotation, a stretch, a shear, a perspective, a clip strip
// and a short line;
// an enclosing layer bounded by the prescaled layer's footprint, not its grid;
// the executor's pass count with no halving (renderer/exec.rs
// `blur_passes`). No GL context; the pixels are alloy/tests/mask_blur.rs.

use crate::prelude::*;
use crate::renderer::blur::{blur_levels, blur_passes, DeviceBlur, BLUR_SIGMA_MIN};
use crate::renderer::blur_passes as scheduled_blur_passes;
use crate::renderer::ramps::RampTable;
use crate::renderer::schedule::{schedule, Options};
use crate::renderer::test_texture;
use crate::renderer::walk::{walk, BatchProgram, Instance, Layer, Walked};
use crate::{
  BlendMode, MaskFilter, Matrix, Paint, PathBuilder, Point, Rect, Size, StrokeCap, TextureSampling, TileMode,
};
use crate::{ClipOperation, Color, ColorSource, DisplayListBuilder, DrawStyle, FillType, ISize, ImageFilter};
use euclid::default::{Box2D, Point2D};

// How far a computed value may sit from the expected one: float noise.
const EPS: f32 = 1e-5;

// The target every walk here draws into, in device pixels.
const TARGET: f32 = 200.0;

// A mask sigma that halves twice (10 to 5 to 2.5, at most BLUR_SIGMA_MAX):
// L = 2, a grid of device pixels over K.
const SIGMA: f32 = 10.0;
const LEVELS: u32 = 2;
const K: f32 = 4.0;

// The device sigma over K, and its reach in the grid: ceil(3 * 2.5).
const GRID_SIGMA: f32 = 2.5;
const GRID_REACH: i32 = 8;

// A mask sigma that halves never (at most BLUR_SIGMA_MAX): no prescale.
const SMALL_SIGMA: f32 = 3.0;

// A stroke of two device pixels: one level keeps it a grid pixel wide.
const STROKE_2PX: f32 = 2.0;

// A stroke under one device pixel: no level keeps it a grid pixel wide.
const THIN_STROKE: f32 = 0.5;

// A fill keeps two grid pixels (walk.rs PRESCALE_FILL_MIN): a dot four
// device pixels across takes one level, one three across none.
const DOT: f32 = 4.0;
const SPECK: f32 = 3.0;

// The narrow side of the rotated fills, local units: five pixels, one
// level (5 / 2 grid pixels), under a 45-degree rotation whose axis-aligned
// box is about 88 pixels a side.
const NARROW: f32 = 5.0;
const LONG: f32 = 120.0;
const DEGREES: f32 = 45.0;

// The perspective stroke: eight local units wide along x from 0 to
// PERSPECTIVE_SPAN, under m14 = PERSPECTIVE_STEEP, so w' reaches 4.6 at the
// far end and the stroke is under two device pixels there.
const PERSPECTIVE_STROKE: f32 = 8.0;
const PERSPECTIVE_SPAN: f32 = 900.0;
const PERSPECTIVE_STEEP: f32 = 0.004;

// The anisotropic cases: a stretch along y after a 45-degree rotation,
// and a shear of x by y; the thin fill's sides under the shear.
const STRETCH: f32 = 10.0;
const SHEAR: f32 = 5.0;
const SHEARED_WIDE: f32 = 120.0;
const SHEARED_THIN: f32 = 6.0;

// The perspective lines: a diagonal one (from DIAGONAL_FROM to
// DIAGONAL_TO, PERSPECTIVE_STROKE wide) and a vertical one at
// FAR_X, FAR_WIDTH wide (about 1.9 device pixels there).
const DIAGONAL_FROM: (f32, f32) = (400.0, 0.0);
const DIAGONAL_TO: (f32, f32) = (500.0, 100.0);
const FAR_X: f32 = 900.0;
const FAR_WIDTH: f32 = 40.0;

// A sigma that halves three times (20 to 2.5): a grid of eight device
// pixels, and the clip strip three device pixels tall that holds no grid
// pixel center at that scale.
const STRIP_SIGMA: f32 = 20.0;
const STRIP_LEVELS: u32 = 3;
const STRIP_TOP: f32 = 101.0;
const STRIP_HEIGHT: f32 = 3.0;

// The short line: one pixel long, twenty wide.
const SHORT: f32 = 1.0;
const WIDE: f32 = 20.0;

// A sigma that halves four times (40 to 2.5), and a card-sized fill whose
// narrowest side (80 device pixels) allows six.
const LARGE_SIGMA: f32 = 40.0;
const LARGE_LEVELS: u32 = 4;

// The clip edge of the fractional cases, off the grid's lines (98 / K =
// 24.5), and a target side off them too (202 / K = 50.5).
const CLIP_EDGE: f32 = 98.0;
const ODD_TARGET: f32 = 202.0;

// The local sigma of the clamp-blurred group around a prescaled layer.
const GROUP_SIGMA: f32 = 2.0;

// The texture of the image-source case: its GL name and side.
const TEXTURE_NAME: u32 = 9;
const TEXTURE_SIDE: i64 = 16;

// The group alpha of the nested case.
const HALF: f32 = 0.5;

// The perspective coefficient (m14) of the projective case: w' = 1 + x /
// 1000, in front of the eye over the whole target.
const PERSPECTIVE: f32 = 0.001;

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
  Rect::new(Point::new(x, y), Size::new(w, h))
}

fn ibox(x0: i32, y0: i32, x1: i32, y1: i32) -> Box2D<i32> {
  Box2D::new(Point2D::new(x0, y0), Point2D::new(x1, y1))
}

fn walked(b: DisplayListBuilder) -> Walked {
  walked_at(b, TARGET)
}

// `b` walked into a square target of `side` device pixels.
fn walked_at(b: DisplayListBuilder, side: f32) -> Walked {
  let list = b.build().expect("a builder always builds a list");
  walk(&list, ISize::new(side as i64, side as i64), &mut RampTable::new())
}

// The prescale of the one layer `paint` draws an oval of `bounds` in.
fn oval_prescale(bounds: Rect, paint: &Paint) -> u32 {
  let mut b = DisplayListBuilder::new(None);
  b.draw_oval(&bounds, paint);
  let out = walked(b);
  assert_eq!(out.layers.len(), 1);
  out.layers[0].prescale
}

fn programs(out: &Walked) -> Vec<BatchProgram> {
  out.batches.iter().map(|b| b.program).collect()
}

fn approx(got: [f32; 4], want: [f32; 4]) -> bool {
  got.iter().zip(want.iter()).all(|(a, b)| (a - b).abs() < EPS)
}

fn near(a: f32, b: f32) -> bool {
  (a - b).abs() < EPS
}

// An opaque paint with a mask blur of `sigma`.
fn masked(sigma: f32) -> Paint {
  let mut paint = Paint::default();
  paint.set_color(Color::new_srgba(1.0, 0.0, 0.0, 1.0)).set_mask_filter(&MaskFilter::blur(sigma));
  paint
}

// u and v of the composite's texel rows at the device point (x, y).
fn texel(i: &Instance, x: f32, y: f32) -> (f32, f32) {
  let u = i.grad_x[0] * x + i.grad_x[1] * y + i.grad_x[2];
  let v = i.grad_y[0] * x + i.grad_y[1] * y + i.grad_y[2];
  (u, v)
}

// u and v at the device point (x, y) as the spec reads them: the point
// over K in the grid, on the unit square over `drawn`, v flipped.
fn expected_texel(layer: &Layer, x: f32, y: f32) -> (f32, f32) {
  let d = layer.drawn;
  let u = (x / K - d.min.x as f32) / d.width() as f32;
  let v = 1.0 - (y / K - d.min.y as f32) / d.height() as f32;
  (u, v)
}

// The oval every case draws: device (40, 40) to (120, 120), so (10, 10) to
// (30, 30) in the grid.
fn oval() -> Rect {
  rect(40.0, 40.0, 80.0, 80.0)
}

#[test]
fn the_sigma_halves_twice() {
  assert_eq!(blur_levels(SIGMA, SIGMA), LEVELS);
  assert_eq!(blur_levels(SMALL_SIGMA, SMALL_SIGMA), 0);
}

#[test]
fn a_mask_blurred_oval_draws_prescaled() {
  let mut b = DisplayListBuilder::new(None);
  b.draw_oval(&oval(), &masked(SIGMA));
  let out = walked(b);
  assert_eq!(programs(&out), vec![BatchProgram::LayerBegin, BatchProgram::Shape, BatchProgram::LayerEnd]);
  let layer = &out.layers[0];
  assert_eq!(layer.prescale, LEVELS);
  assert_eq!(layer.blur, Some(DeviceBlur { sigma_x: GRID_SIGMA, sigma_y: GRID_SIGMA, tile: TileMode::Decal }));
  assert_eq!(layer.clamp, None);
  // The grid box (10, 10) to (30, 30) grown by the reach there.
  let (lo, hi) = (10 - GRID_REACH, 30 + GRID_REACH);
  assert_eq!(layer.drawn, ibox(lo, lo, hi, hi));
  // The footprint: `drawn` times K, within the target.
  let (lo, hi) = (lo * K as i32, hi * K as i32);
  assert_eq!(layer.rect, ibox(lo, lo, hi, hi));
  // The oval inside sits at its device position over K: its map is the
  // identity followed by the scale, its clip the target's grid.
  let shape = &out.instances[0];
  assert!(approx(shape.linear, [1.0 / K, 0.0, 0.0, 1.0 / K]), "{:?}", shape.linear);
  assert!(near(shape.offset_kind_stroke[0], 0.0) && near(shape.offset_kind_stroke[1], 0.0));
  assert!(approx(shape.rect, [40.0, 40.0, 80.0, 80.0]), "{:?}", shape.rect);
  let grid = TARGET / K;
  assert!(approx(shape.clip, [0.0, 0.0, grid, grid]), "{:?}", shape.clip);
  // The composite covers `rect` and maps it onto the unit square over
  // `drawn`: its corners to (0, 1) and (1, 0), an inner point as the
  // grid reads it.
  let composite = &layer.composite;
  assert!(approx(composite.rect, [lo as f32, lo as f32, (hi - lo) as f32, (hi - lo) as f32]), "{:?}", composite.rect);
  let (u, v) = texel(composite, lo as f32, lo as f32);
  assert!(near(u, 0.0) && near(v, 1.0), "{u} {v}");
  let (u, v) = texel(composite, hi as f32, hi as f32);
  assert!(near(u, 1.0) && near(v, 0.0), "{u} {v}");
  for (x, y) in [(80.0, 44.0), (13.0, 147.0)] {
    let (u, v) = texel(composite, x, y);
    let (eu, ev) = expected_texel(layer, x, y);
    assert!(near(u, eu) && near(v, ev), "({x}, {y}): {u} {v}, expected {eu} {ev}");
  }
  assert!(approx(composite.tex, [0.0, 1.0, 1.0, 0.0]), "{:?}", composite.tex);
}

#[test]
fn a_clip_that_cuts_the_footprint_keeps_the_rows() {
  // CLIP_EDGE is not a multiple of K: `drawn` rounds the grid clip (24.5)
  // out to 25, the footprint is cut back to CLIP_EDGE.
  let clip_x = CLIP_EDGE;
  let mut b = DisplayListBuilder::new(None);
  b.clip_rect(&rect(0.0, 0.0, clip_x, TARGET), ClipOperation::Intersect);
  b.draw_oval(&oval(), &masked(SIGMA));
  let out = walked(b);
  let layer = &out.layers[0];
  assert_eq!(layer.prescale, LEVELS);
  let (lo, hi) = (10 - GRID_REACH, 30 + GRID_REACH);
  assert_eq!(layer.drawn, ibox(lo, lo, 25, hi));
  assert_eq!(layer.rect, ibox(lo * K as i32, lo * K as i32, clip_x as i32, hi * K as i32));
  let composite = &layer.composite;
  assert!(approx(composite.clip, [0.0, 0.0, clip_x, TARGET]), "{:?}", composite.clip);
  // Two device points: the footprint's corner and a point at the clip's
  // edge, both where the grid has them.
  for (x, y) in [(layer.rect.min.x as f32, layer.rect.min.y as f32), (clip_x, 100.0)] {
    let (u, v) = texel(composite, x, y);
    let (eu, ev) = expected_texel(layer, x, y);
    assert!(near(u, eu) && near(v, ev), "({x}, {y}): {u} {v}, expected {eu} {ev}");
  }
  // The right corner texel is short of 1: the footprint covers a
  // sub-square of the unit square over `drawn`.
  let (u1, _) = expected_texel(layer, clip_x, 0.0);
  assert!(u1 < 1.0);
  assert!(approx(composite.tex, [0.0, 1.0, u1, 0.0]), "{:?}", composite.tex);
}

#[test]
fn a_sigma_that_does_not_halve_is_not_prescaled() {
  let mut b = DisplayListBuilder::new(None);
  b.draw_oval(&oval(), &masked(SMALL_SIGMA));
  let out = walked(b);
  let layer = &out.layers[0];
  assert_eq!(layer.prescale, 0);
  assert_eq!(layer.drawn, layer.rect);
  assert_eq!(layer.blur, Some(DeviceBlur { sigma_x: SMALL_SIGMA, sigma_y: SMALL_SIGMA, tile: TileMode::Decal }));
  assert!(approx(out.instances[0].linear, [1.0, 0.0, 0.0, 1.0]), "{:?}", out.instances[0].linear);
  assert!(approx(layer.composite.tex, [0.0, 1.0, 1.0, 0.0]), "{:?}", layer.composite.tex);
}

#[test]
fn a_stroke_caps_the_prescale_by_its_device_width() {
  // A stroke two device pixels wide: one level keeps it a grid pixel wide.
  let mut paint = masked(SIGMA);
  paint.set_draw_style(DrawStyle::Stroke).set_stroke_width(STROKE_2PX);
  assert_eq!(oval_prescale(oval(), &paint), 1);
  let mut b = DisplayListBuilder::new(None);
  b.draw_line(Point::new(40.0, 160.0), Point::new(160.0, 160.0), &paint);
  let out = walked(b);
  assert_eq!(out.layers[0].prescale, 1);
  // Under a scale by 2 the same local width is four device pixels: both
  // levels. anvil has no hairline (walk.rs `walk`): the width is the op's
  // own under the map.
  let mut b = DisplayListBuilder::new(None);
  b.scale(2.0, 2.0);
  b.draw_oval(&rect(20.0, 20.0, 40.0, 40.0), &paint);
  let out = walked(b);
  assert_eq!(out.layers[0].prescale, LEVELS);
  // Under one device pixel: no prescale, the op at full resolution.
  paint.set_stroke_width(THIN_STROKE);
  assert_eq!(oval_prescale(oval(), &paint), 0);
}

#[test]
fn a_card_sized_fill_keeps_the_full_prescale() {
  assert_eq!(blur_levels(LARGE_SIGMA, LARGE_SIGMA), LARGE_LEVELS);
  assert_eq!(oval_prescale(oval(), &masked(LARGE_SIGMA)), LARGE_LEVELS);
}

#[test]
fn a_small_dot_caps_the_prescale_by_its_size() {
  assert_eq!(oval_prescale(rect(100.0, 100.0, DOT, DOT), &masked(SIGMA)), 1);
  assert_eq!(oval_prescale(rect(100.0, 100.0, SPECK, SPECK), &masked(SIGMA)), 0);
  // The smaller side decides: a long thin bar.
  assert_eq!(oval_prescale(rect(40.0, 100.0, 120.0, DOT), &masked(SIGMA)), 1);
}

// A rotation by DEGREES about the target's center.
fn rotated() -> Matrix {
  let c = TARGET / 2.0;
  Matrix::rotation(0.0, 0.0, 1.0, euclid::Angle::degrees(DEGREES)).then(&Matrix::translation(c, c, 0.0))
}

#[test]
fn a_rotated_thin_fill_stays_thin() {
  // A thin oval and a thin rect (a fixed-function blend keeps it off the
  // analytic shadow) about the origin, rotated: their narrow side, not the
  // axis-aligned box, caps the prescale.
  let shape = rect(-NARROW / 2.0, -LONG / 2.0, NARROW, LONG);
  let mut plus = masked(LARGE_SIGMA);
  plus.set_blend_mode(BlendMode::Plus);
  let mut b = DisplayListBuilder::new(None);
  b.transform(&rotated());
  b.draw_oval(&shape, &masked(LARGE_SIGMA));
  b.draw_rect(&shape, &plus);
  let out = walked(b);
  assert_eq!(out.layers.len(), 2);
  assert!(
    out.layers.iter().all(|l| l.prescale == 1),
    "{:?}",
    out.layers.iter().map(|l| l.prescale).collect::<Vec<_>>()
  );
}

#[test]
fn perspective_measures_a_stroke_at_its_far_end() {
  let line = |m: Matrix| {
    let mut paint = masked(LARGE_SIGMA);
    paint.set_stroke_width(PERSPECTIVE_STROKE);
    let mut b = DisplayListBuilder::new(None);
    b.transform(&m);
    b.draw_line(Point::new(0.0, 100.0), Point::new(PERSPECTIVE_SPAN, 100.0), &paint);
    walked(b).layers[0].prescale
  };
  // Eight device pixels at w' = 1: three levels.
  assert_eq!(line(Matrix::identity()), 3);
  // Under two at the far end: none.
  let mut m = Matrix::identity();
  m.m14 = PERSPECTIVE_STEEP;
  assert_eq!(line(m), 0);
}

#[test]
fn a_stroke_under_rotation_then_stretch_keeps_its_device_width() {
  // Rotated 45 degrees, then stretched by STRETCH along y: both axis
  // images are about 7 long, but the map's smallest scale is 1, so a 2-px
  // line stays about 2 device pixels wide: one level, not three.
  let c = TARGET / 2.0;
  let m = Matrix::rotation(0.0, 0.0, 1.0, euclid::Angle::degrees(DEGREES))
    .then(&Matrix::scale(1.0, STRETCH, 1.0))
    .then(&Matrix::translation(c, c, 0.0));
  let mut paint = masked(SIGMA);
  paint.set_stroke_width(STROKE_2PX);
  let mut b = DisplayListBuilder::new(None);
  b.transform(&m);
  b.draw_line(Point::new(-10.0, 0.0), Point::new(10.0, 0.0), &paint);
  assert_eq!(walked(b).layers[0].prescale, 1);
}

#[test]
fn a_sheared_thin_fill_stays_thin() {
  // x' = x + SHEAR y: a 120 x 6 oval becomes a parallelogram whose
  // long sides stay 6 apart (its narrow width), though its y axis image
  // is about 5 long: one level, not three.
  let c = TARGET / 2.0;
  let mut shear = Matrix::identity();
  shear.m21 = SHEAR;
  let m = shear.then(&Matrix::translation(c, c, 0.0));
  let mut b = DisplayListBuilder::new(None);
  b.transform(&m);
  let shape = rect(-SHEARED_WIDE / 2.0, -SHEARED_THIN / 2.0, SHEARED_WIDE, SHEARED_THIN);
  b.draw_oval(&shape, &masked(LARGE_SIGMA));
  assert_eq!(walked(b).layers[0].prescale, 1);
}

#[test]
fn perspective_measures_along_the_w_gradient() {
  let mut m = Matrix::identity();
  m.m14 = PERSPECTIVE_STEEP;
  let line = |from: (f32, f32), to: (f32, f32), width: f32, m: &Matrix| {
    let mut paint = masked(LARGE_SIGMA);
    paint.set_stroke_width(width);
    let mut b = DisplayListBuilder::new(None);
    b.transform(m);
    b.draw_line(Point::new(from.0, from.1), Point::new(to.0, to.1), &paint);
    walked(b).layers[0].prescale
  };
  // A diagonal line: eight device pixels wide unmapped (three levels; the
  // same line moved into the target, which the unmapped one misses);
  // dividing by the largest w' (about 3) would leave one level, but along
  // the w' gradient the scale falls like 1 / w'^2: under one device pixel.
  let shift = |p: (f32, f32)| (p.0 - DIAGONAL_FROM.0 + TARGET / 4.0, p.1);
  assert_eq!(line(shift(DIAGONAL_FROM), shift(DIAGONAL_TO), PERSPECTIVE_STROKE, &Matrix::identity()), 3);
  assert_eq!(line(DIAGONAL_FROM, DIAGONAL_TO, PERSPECTIVE_STROKE, &m), 0);
  // A vertical line 40 wide at x = 900: dividing by w' (4.6) would leave
  // about 8.7 pixels, three levels; its device width is about 1.9.
  assert_eq!(line((FAR_X, 0.0), (FAR_X, 100.0), FAR_WIDTH, &m), 0);
}

#[test]
fn a_clip_strip_narrower_than_the_grid_caps_the_prescale() {
  assert_eq!(blur_levels(STRIP_SIGMA, STRIP_SIGMA), STRIP_LEVELS);
  assert_eq!(oval_prescale(oval(), &masked(STRIP_SIGMA)), STRIP_LEVELS);
  // The strip holds no grid pixel center at 1/8: the op draws at full
  // resolution, and its layer composites the strip.
  let mut b = DisplayListBuilder::new(None);
  b.clip_rect(&rect(0.0, STRIP_TOP, TARGET, STRIP_HEIGHT), ClipOperation::Intersect);
  b.draw_oval(&oval(), &masked(STRIP_SIGMA));
  let out = walked(b);
  let layer = &out.layers[0];
  assert_eq!(layer.prescale, 0);
  assert_eq!((layer.rect.min.y, layer.rect.max.y), (STRIP_TOP as i32, (STRIP_TOP + STRIP_HEIGHT) as i32));
}

#[test]
fn a_short_line_caps_the_prescale_by_its_length() {
  let line = |cap: StrokeCap| {
    let mut paint = masked(LARGE_SIGMA);
    paint.set_stroke_width(WIDE).set_stroke_cap(cap);
    let mut b = DisplayListBuilder::new(None);
    b.draw_line(Point::new(100.0, 100.0), Point::new(100.0 + SHORT, 100.0), &paint);
    walked(b).layers[0].prescale
  };
  // Butt: one pixel long, none.
  assert_eq!(line(StrokeCap::Butt), 0);
  // Round: the caps make it 21 long, its width 20 decides: four levels.
  assert_eq!(line(StrokeCap::Round), LARGE_LEVELS);
}

#[test]
fn an_image_source_is_never_prescaled() {
  let texture = test_texture(TEXTURE_NAME, ISize::new(TEXTURE_SIDE, TEXTURE_SIDE));
  let source = ColorSource::image(&texture, TileMode::Clamp, TileMode::Clamp, TextureSampling::Linear, None);
  let mut paint = masked(SIGMA);
  paint.set_color_source(&source);
  assert_eq!(oval_prescale(oval(), &paint), 0);
  // A gradient source is.
  let stops = [Color::new_srgba(1.0, 0.0, 0.0, 1.0), Color::new_srgba(0.0, 0.0, 1.0, 1.0)];
  let gradient =
    ColorSource::linear_gradient(Point::zero(), Point::new(TARGET, 0.0), &stops, &[0.0, 1.0], TileMode::Clamp, None);
  paint.set_color_source(&gradient);
  assert_eq!(oval_prescale(oval(), &paint), LEVELS);
}

#[test]
fn the_grid_clip_is_fractional() {
  // The content's clip box is the device clip over K, not rounded out: the
  // per-fragment test at grid pixel centers cuts where the device clip
  // does, to within a grid pixel, with no whole grid pixel past the edge.
  let cut = |sigma: f32, side: f32| {
    let mut b = DisplayListBuilder::new(None);
    b.clip_rect(&rect(0.0, 0.0, CLIP_EDGE, side), ClipOperation::Intersect);
    b.draw_oval(&oval(), &masked(sigma));
    let out = walked_at(b, side);
    (out.layers[0].prescale, out.instances[0].clip)
  };
  let (levels, grid) = cut(SIGMA, TARGET);
  assert_eq!(levels, LEVELS);
  let (levels, device) = cut(SMALL_SIGMA, TARGET);
  assert_eq!(levels, 0);
  assert_eq!(device[2], CLIP_EDGE);
  assert!(near(grid[2] * K, device[2]), "{grid:?} {device:?}");
  // The target's right and bottom edges alike.
  let (_, grid) = cut(SIGMA, ODD_TARGET);
  assert!(near(grid[3] * K, ODD_TARGET), "{grid:?}");
}

#[test]
fn a_mask_blurred_path_draws_its_mesh_prescaled() {
  let mut pb = PathBuilder::default();
  pb.move_to(Point::new(40.0, 40.0)).line_to(Point::new(120.0, 40.0)).line_to(Point::new(40.0, 120.0)).close();
  let path = pb.build(FillType::NonZero);
  let mut b = DisplayListBuilder::new(None);
  b.draw_path(&path, &masked(SIGMA));
  let out = walked(b);
  assert_eq!(programs(&out), vec![BatchProgram::LayerBegin, BatchProgram::Mesh, BatchProgram::LayerEnd]);
  let layer = &out.layers[0];
  assert_eq!(layer.prescale, LEVELS);
  let draw = &out.mesh_draws[0];
  assert!(approx(draw.map.linear, [1.0 / K, 0.0, 0.0, 1.0 / K]), "{:?}", draw.map.linear);
  let grid = TARGET / K;
  assert!(draw.clip[2] <= grid && draw.clip[3] <= grid, "{:?}", draw.clip);
  let (lo, hi) = (10 - GRID_REACH, 30 + GRID_REACH);
  assert_eq!(layer.drawn, ibox(lo, lo, hi, hi));
  assert_eq!(layer.rect, ibox(lo * K as i32, lo * K as i32, hi * K as i32, hi * K as i32));
}

#[test]
fn the_grid_scale_follows_a_perspective_map() {
  let mut m = Matrix::identity();
  m.m14 = PERSPECTIVE;
  let mut b = DisplayListBuilder::new(None);
  b.transform(&m);
  b.draw_oval(&oval(), &masked(SIGMA));
  let out = walked(b);
  assert_eq!(out.layers[0].prescale, LEVELS);
  // The projected point scales: x' and y' (and their offsets) over K, w'
  // as it was.
  let shape = &out.instances[0];
  assert!(approx(shape.linear, [1.0 / K, 0.0, 0.0, 1.0 / K]), "{:?}", shape.linear);
  assert!(approx(shape.persp, [PERSPECTIVE, 0.0, 1.0, 0.0]), "{:?}", shape.persp);
}

// The oval of the nested cases, away from the origin: device (120, 120)
// to (180, 180), (30, 30) to (45, 45) in the grid, so a union that took the
// grid's boxes would reach toward the origin.
fn far_oval() -> Rect {
  rect(120.0, 120.0, 60.0, 60.0)
}

#[test]
fn a_prescaled_layer_in_a_group_bounds_the_group_by_its_footprint() {
  let mut group = Paint::default();
  group.set_color(Color::new_srgba(0.0, 0.0, 0.0, HALF));
  let mut b = DisplayListBuilder::new(None);
  b.save_layer(&Rect::zero(), Some(&group));
  b.draw_oval(&far_oval(), &masked(SIGMA));
  b.restore();
  let out = walked(b);
  assert_eq!(out.layers.len(), 2);
  let (outer, inner) = (&out.layers[0], &out.layers[1]);
  assert_eq!((outer.prescale, inner.prescale), (0, LEVELS));
  assert!(!outer.folded);
  // The grid box (30 - 8, 30 - 8) on, cut to the grid's target: the
  // footprint four times that.
  assert_eq!(inner.drawn, ibox(22, 22, 50, 50));
  assert_eq!(inner.rect, ibox(88, 88, 200, 200));
  assert_eq!(outer.rect, inner.rect);
  assert_eq!(outer.drawn, outer.rect);
}

#[test]
fn a_clamp_blurred_group_clamps_to_the_prescaled_footprint() {
  let mut group = Paint::default();
  group.set_image_filter(&ImageFilter::gaussian_blur(GROUP_SIGMA, GROUP_SIGMA, TileMode::Clamp));
  let mut b = DisplayListBuilder::new(None);
  b.save_layer(&Rect::zero(), Some(&group));
  b.draw_oval(&far_oval(), &masked(SIGMA));
  b.restore();
  let out = walked(b);
  let (outer, inner) = (&out.layers[0], &out.layers[1]);
  assert_eq!(inner.prescale, LEVELS);
  // The group's content is the inner footprint alone.
  assert_eq!(outer.clamp, Some(inner.rect));
  // Grown by the group's reach (ceil(3 * 2)), cut to the target.
  assert_eq!(outer.rect, ibox(82, 82, 200, 200));
}

#[test]
fn the_scissor_leaves_the_grid_out() {
  // A clip clear of the origin: the content's grid clips (15 to 35) lie
  // outside it, the composite's device clip is the clip itself.
  let mut b = DisplayListBuilder::new(None);
  b.clip_rect(&rect(60.0, 60.0, 80.0, 80.0), ClipOperation::Intersect);
  b.draw_oval(&oval(), &masked(SIGMA));
  let out = walked(b);
  assert_eq!(out.layers[0].prescale, LEVELS);
  assert_eq!(out.scissor, Some(ibox(60, 60, 140, 140)));
}

#[test]
fn a_prescaled_layer_runs_no_halving() {
  let mut b = DisplayListBuilder::new(None);
  b.draw_oval(&oval(), &masked(SIGMA));
  let out = walked(b);
  let target = (TARGET as i32, TARGET as i32);
  let options = Options { ahead: true, atlas: Some(target), group: false, target };
  let sched = schedule(&out.batches, &out.layers, &|i| out.batch_bounds(i), options);
  // A horizontal and a vertical pass in the grid, no halving: two passes
  // fewer than the device blur would draw.
  let passes = scheduled_blur_passes(&sched, &out.batches, &out.layers);
  assert_eq!(passes, 2);
  assert_eq!(passes, blur_passes(GRID_SIGMA, GRID_SIGMA, false));
  assert_eq!(blur_passes(SIGMA, SIGMA, false), passes + LEVELS);
  const { assert!(GRID_SIGMA >= BLUR_SIGMA_MIN) };
}
