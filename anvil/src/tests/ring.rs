// The shadow ring (renderer/walk.rs `shadow_hole`, `shadow_ring`,
// `push_shadow`): a cutout shadow whose hole is large drawn as up to four
// strips around the hole instead of one quad, pure and through the walk,
// with no GL context.

use crate::prelude::*;
use crate::renderer::ramps::RampTable;
use crate::renderer::report;
use crate::renderer::walk::{
  shadow_hole, shadow_ring, walk, BatchProgram, Instance, Walked, HARD_SHADOW_SIGMA, KIND_SHADOW, ROUNDED_SPLIT_MARGIN,
  SHADOW_REACH_SIGMAS, SHADOW_RING_AREA,
};
use crate::Size;
use crate::{ClipOperation, Color, DisplayListBuilder, ISize, MaskFilter, Matrix, Paint, Point, Rect, RoundingRadii};

// How far a computed value may sit from the expected one: float noise.
const EPS: f32 = 1e-3;

// The target every walk here draws into, in device pixels: large enough
// for the cards.
const TARGET: f32 = 1000.0;

// The card: 200 x 140 at radius 16, its shadow 8 below it at sigma 8.
const CARD_X: f32 = 100.0;
const CARD_Y: f32 = 100.0;
const CARD_W: f32 = 200.0;
const CARD_H: f32 = 140.0;
const CARD_RADIUS: f32 = 16.0;
const SHADOW_DY: f32 = 8.0;
const SIGMA: f32 = 8.0;

// The radii of the uneven hole case, CSS order.
const RADII: [f32; 4] = [4.0, 6.0, 8.0, 2.0];

// The hard shadow's offset, on both axes: the card mostly outside its quad.
const HARD_OFFSET: f32 = 24.0;

// The side of the square hole the area cases build on (its area is
// SHADOW_RING_AREA).
const HOLE_SIDE: f32 = 64.0;

// The pill: as wide as the card, its radius half its height.
const PILL_H: f32 = 40.0;

// The rotation of the rotated case, in degrees.
const DEGREES: f32 = 10.0;

// The uniform scale of the scaled case, and the square cutout's local side:
// its hole under the area in local units, over it in device pixels.
const SCALE: f32 = 2.0;
const SCALED_CUT: f32 = 40.0;

// The group alpha of the fold case.
const HALF: f32 = 0.5;

// The shadow's straight color.
const ALPHA: f32 = 0.5;

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
  Rect::new(Point::new(x, y), Size::new(w, h))
}

fn walked(b: DisplayListBuilder) -> Walked {
  let list = b.build().expect("a builder always builds a list");
  walk(&list, ISize::new(TARGET as i64, TARGET as i64), &mut RampTable::new())
}

fn masked(sigma: f32) -> Paint {
  let mut paint = Paint::default();
  paint.set_color(Color::new_srgba(0.0, 0.0, 0.0, ALPHA)).set_mask_filter(&MaskFilter::blur(sigma));
  paint
}

fn opaque() -> Paint {
  let mut paint = Paint::default();
  paint.set_color(Color::new_srgba(1.0, 1.0, 1.0, 1.0));
  paint
}

fn card() -> Rect {
  rect(CARD_X, CARD_Y, CARD_W, CARD_H)
}

// The card's shadow: its rounded rect SHADOW_DY below it.
fn card_shadow() -> Rect {
  card().translate(euclid::default::Vector2D::new(0.0, SHADOW_DY))
}

// A cutout shadow: `shape` blurred by `paint`, under `cut` (rounded by
// `radii`) as a difference clip.
fn cutout(b: &mut DisplayListBuilder, cut: &Rect, radii: [f32; 4], shape: &Rect, paint: &Paint) {
  let radii = RoundingRadii::circular(radii);
  b.save();
  b.clip_rounded_rect(cut, &radii, ClipOperation::Difference);
  b.draw_rounded_rect(shape, &radii, paint);
  b.restore();
}

// The card's cutout shadow alone.
fn card_walk() -> Walked {
  let mut b = DisplayListBuilder::new(None);
  cutout(&mut b, &card(), [CARD_RADIUS; 4], &card_shadow(), &masked(SIGMA));
  walked(b)
}

fn shadows(out: &Walked) -> Vec<&Instance> {
  out.instances.iter().filter(|i| i.offset_kind_stroke[2] == KIND_SHADOW).collect()
}

fn local(i: &Instance) -> Rect {
  let [x, y, w, h] = i.rect;
  rect(x, y, w, h)
}

// The pieces tile `quad` less `hole`: their areas sum to it, no two
// overlap, and together they span the quad's box.
fn assert_tiles(pieces: &[Rect], quad: &Rect, hole: &Rect) {
  let sum: f32 = pieces.iter().map(|p| p.area()).sum();
  let want = quad.area() - hole.intersection(quad).map_or(0.0, |h| h.area());
  assert!((sum - want).abs() < EPS * want, "{sum} vs {want}");
  for (n, a) in pieces.iter().enumerate() {
    for b in &pieces[n + 1..] {
      assert!(!a.intersects(b), "{a:?} overlaps {b:?}");
    }
  }
  let union = pieces.iter().skip(1).fold(pieces[0], |u, p| u.union(p));
  assert!((union.min() - quad.min()).length() < EPS && (union.max() - quad.max()).length() < EPS, "{union:?}");
}

#[test]
fn a_large_cutout_shadow_draws_as_four_strips_in_one_batch() {
  let out = card_walk();
  assert_eq!(out.batches.len(), 1);
  let batch = &out.batches[0];
  assert_eq!((batch.program, batch.count, batch.stencil), (BatchProgram::Shadow, 4, 0));
  assert!(out.clip_draws.is_empty());
  assert_eq!(report(&out).instances, 4);
  assert_eq!(report(&out).draw_calls, 1);

  let shape = card_shadow();
  let reach = SHADOW_REACH_SIGMAS * SIGMA;
  let quad = shape.inflate(reach, reach);
  let hole = shadow_hole(&card(), [CARD_RADIUS; 4], ROUNDED_SPLIT_MARGIN);
  // Every strip carries what the one quad would: the shape, its radii, the
  // sigma, the color and the cutout.
  for i in shadows(&out) {
    assert_eq!(i.tex, [shape.origin.x, shape.origin.y, shape.size.width, shape.size.height]);
    assert_eq!(i.radii, [CARD_RADIUS; 4]);
    assert_eq!(i.offset_kind_stroke[3], SIGMA);
    assert_eq!(i.color, [0.0, 0.0, 0.0, ALPHA]);
    assert_eq!(i.grad_x, [0.0, -SHADOW_DY, CARD_W, CARD_H]);
    assert_eq!(i.grad_y, [CARD_RADIUS; 4]);
    assert_eq!(i.persp, [0.0, 0.0, 1.0, 0.0]);
  }
  let pieces: Vec<Rect> = out.instances.iter().map(local).collect();
  assert_tiles(&pieces, &quad, &hole);
}

#[test]
fn the_hole_is_the_cutout_inset_by_its_larger_corners_and_the_margin() {
  let cut = rect(10.0, 20.0, 100.0, 80.0);
  let [tl, tr, br, bl] = RADII;
  let m = ROUNDED_SPLIT_MARGIN;
  let hole = shadow_hole(&cut, RADII, m);
  assert_eq!(hole.min_x(), cut.min_x() + tl.max(bl) + m);
  assert_eq!(hole.max_x(), cut.max_x() - tr.max(br) - m);
  assert_eq!(hole.min_y(), cut.min_y() + tl.max(tr) + m);
  assert_eq!(hole.max_y(), cut.max_y() - bl.max(br) - m);
  assert_eq!((hole.min_x(), hole.min_y(), hole.max_x(), hole.max_y()), (15.0, 27.0, 101.0, 91.0));

  // The ring around it: four strips, the quad less the hole.
  let quad = cut.inflate(SIGMA, SIGMA);
  let strips = shadow_ring(&quad, &hole);
  assert_eq!(strips.len(), 4);
  assert_tiles(&strips, &quad, &hole);
  // A hole on the quad's left edge leaves no left strip.
  let flush = rect(quad.min_x(), hole.min_y(), hole.max_x() - quad.min_x(), hole.size.height);
  let strips = shadow_ring(&quad, &flush);
  assert_eq!(strips.len(), 3);
  assert_tiles(&strips, &quad, &flush);
}

// A rect cutout whose hole is HOLE_SIDE wide and `hole_h` high at scale 1,
// under a shadow of its own size.
fn square_walk(hole_h: f32) -> Walked {
  let m = ROUNDED_SPLIT_MARGIN;
  let cut = rect(CARD_X, CARD_Y, HOLE_SIDE + 2.0 * m, hole_h + 2.0 * m);
  let mut b = DisplayListBuilder::new(None);
  cutout(&mut b, &cut, [0.0; 4], &cut, &masked(SIGMA));
  walked(b)
}

#[test]
fn a_hole_under_the_ring_area_stays_one_quad() {
  let below = SHADOW_RING_AREA / HOLE_SIDE - 1.0 / HOLE_SIDE;
  assert_eq!(HOLE_SIDE * below, SHADOW_RING_AREA - 1.0);
  assert_eq!(shadows(&square_walk(below)).len(), 1);
  assert_eq!(HOLE_SIDE * HOLE_SIDE, SHADOW_RING_AREA);
  assert_eq!(shadows(&square_walk(HOLE_SIDE)).len(), 4);
}

#[test]
fn a_pill_cutout_has_no_hole_and_stays_one_quad() {
  let pill = rect(CARD_X, CARD_Y, CARD_W, PILL_H);
  let radius = PILL_H * 0.5;
  assert!(shadow_hole(&pill, [radius; 4], ROUNDED_SPLIT_MARGIN).is_empty());
  let mut b = DisplayListBuilder::new(None);
  let shape = pill.translate(euclid::default::Vector2D::new(0.0, SHADOW_DY));
  cutout(&mut b, &pill, [radius; 4], &shape, &masked(SIGMA));
  let out = walked(b);
  assert_eq!(shadows(&out).len(), 1);
  assert_eq!(out.instances[0].rect[2], CARD_W + 2.0 * SHADOW_REACH_SIGMAS * SIGMA);
}

#[test]
fn a_hard_offset_shadow_rings_only_where_its_hole_meets_its_quad() {
  let shape = card().translate(euclid::default::Vector2D::new(HARD_OFFSET, HARD_OFFSET));
  let mut b = DisplayListBuilder::new(None);
  b.save();
  b.clip_rect(&card(), ClipOperation::Difference);
  b.draw_rect(&shape, &opaque());
  b.restore();
  let out = walked(b);
  let reach = SHADOW_REACH_SIGMAS * HARD_SHADOW_SIGMA;
  let quad = shape.inflate(reach, reach);
  let hole = shadow_hole(&card(), [0.0; 4], ROUNDED_SPLIT_MARGIN);
  // The card's top and left edges lie outside the quad: only the bottom and
  // right strips remain.
  assert_eq!(shadows(&out).len(), 2);
  assert!(out.instances.iter().all(|i| i.offset_kind_stroke[3] == HARD_SHADOW_SIGMA));
  let pieces: Vec<Rect> = out.instances.iter().map(local).collect();
  assert_tiles(&pieces, &quad, &hole);
}

#[test]
fn a_rotated_cutout_shadow_stays_one_quad() {
  let mut b = DisplayListBuilder::new(None);
  b.transform(&Matrix::rotation(0.0, 0.0, 1.0, euclid::Angle::degrees(DEGREES)));
  cutout(&mut b, &card(), [CARD_RADIUS; 4], &card_shadow(), &masked(SIGMA));
  let out = walked(b);
  assert_eq!(shadows(&out).len(), 1);
}

#[test]
fn under_a_scale_the_margin_is_local_and_the_area_is_device() {
  let cut = rect(CARD_X, CARD_Y, SCALED_CUT, SCALED_CUT);
  let m = ROUNDED_SPLIT_MARGIN / SCALE;
  let hole = shadow_hole(&cut, [0.0; 4], m);
  // Under the area in local units, over it in device pixels.
  assert!(hole.area() < SHADOW_RING_AREA && hole.area() * SCALE * SCALE >= SHADOW_RING_AREA);
  let mut b = DisplayListBuilder::new(None);
  b.scale(SCALE, SCALE);
  cutout(&mut b, &cut, [0.0; 4], &cut, &masked(SIGMA));
  let out = walked(b);
  assert_eq!(shadows(&out).len(), 4);
  // The hole is the cut inset by half a local unit: one device pixel.
  let [top, bottom, left, right] = [0, 1, 2, 3].map(|n| local(&out.instances[n]));
  assert!((top.max_y() - (cut.min_y() + m)).abs() < EPS, "{top:?}");
  assert!((bottom.min_y() - (cut.max_y() - m)).abs() < EPS, "{bottom:?}");
  assert!((left.max_x() - (cut.min_x() + m)).abs() < EPS, "{left:?}");
  assert!((right.min_x() - (cut.max_x() - m)).abs() < EPS, "{right:?}");
}

#[test]
fn a_strip_the_clip_rejects_is_not_pushed() {
  // The card past the target's bottom edge: its bottom strip lies below it.
  let low = card().translate(euclid::default::Vector2D::new(0.0, TARGET - CARD_Y - CARD_H * 0.5));
  let shape = low.translate(euclid::default::Vector2D::new(0.0, SHADOW_DY));
  let mut b = DisplayListBuilder::new(None);
  cutout(&mut b, &low, [CARD_RADIUS; 4], &shape, &masked(SIGMA));
  let out = walked(b);
  assert_eq!(shadows(&out).len(), 3);
  assert!(out.instances.iter().all(|i| i.rect[1] < TARGET), "{:?}", out.instances);
}

#[test]
fn a_ringed_shadow_folds_into_a_faded_group_unless_a_fill_overlaps_it() {
  let mut group = Paint::default();
  group.set_color(Color::new_srgba(0.0, 0.0, 0.0, HALF));
  let radii = RoundingRadii::circular([CARD_RADIUS; 4]);

  // The ringed shadow alone folds: its strips do not overlap.
  let mut b = DisplayListBuilder::new(None);
  b.save_layer(&Rect::zero(), Some(&group));
  cutout(&mut b, &card(), [CARD_RADIUS; 4], &card_shadow(), &masked(SIGMA));
  b.restore();
  let out = walked(b);
  assert_eq!(shadows(&out).len(), 4);
  assert_eq!(out.layers.len(), 1);
  assert!(out.layers[0].folded);
  assert!(out.instances.iter().all(|i| (i.color[3] - ALPHA * HALF).abs() < EPS));

  // With the card's opaque fill over its strips it does not.
  let mut b = DisplayListBuilder::new(None);
  b.save_layer(&Rect::zero(), Some(&group));
  cutout(&mut b, &card(), [CARD_RADIUS; 4], &card_shadow(), &masked(SIGMA));
  b.draw_rounded_rect(&card(), &radii, &opaque());
  b.restore();
  let out = walked(b);
  assert_eq!(out.layers.len(), 1);
  assert!(!out.layers[0].folded);
}
