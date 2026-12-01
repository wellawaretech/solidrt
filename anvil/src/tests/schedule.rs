// The order a draw runs its batches in (renderer/schedule.rs): a layer that
// does not read the pixels beneath it drawn ahead of the frame it
// composites into, children before parents, a backdrop pane where it sits
// in its group (its captures, its filled first stage when it has content,
// its blur stages), an empty layer dropped whole, and the walk's order
// when drawing ahead is off; read off a walk with no GL context.

use crate::prelude::*;
use crate::renderer::ramps::RampTable;
use crate::renderer::schedule::{atlas_sizes, pack, places, schedule, BackdropGroup, Options, Place, Placed, Schedule};
use crate::renderer::schedule::{Stage, Step};
use crate::renderer::walk::{walk, BatchProgram, Walked};
use crate::renderer::{blur_passes, layer_passes, report};
use crate::{
  ClipOperation, Color, ColorFilter, ColorMatrix, DisplayListBuilder, ISize, ImageFilter, Matrix, Paint, Point, Rect,
  Size, TileMode,
};
use euclid::default::{Box2D, Point2D};

// The target every walk here draws into, in device pixels.
const TARGET: f32 = 100.0;

// The group alpha the layers here fade by.
const HALF: f32 = 0.5;

// The backdrop's blur sigma: any blur makes the backdrop a layer.
const SIGMA: f32 = 2.0;

// The rotation the empty case's stencil clip is under, in degrees: anything
// that keeps a rect off the axes, so the clip is a stencil clip.
const DEGREES: f32 = 30.0;

use BatchProgram::{Fill, LayerBegin, LayerEnd};
use Place::Own;
use Step::{AtlasBegin, AtlasEnd, Batch, Blur, Capture, Close, Composite, Open, Target};

// The atlas the packing cases share: the target's size, as the executor
// takes it.
const ATLAS: (i32, i32) = (TARGET as i32, TARGET as i32);

// The area a backdrop group's first stage packs into: the target's bucket
// (layers.rs `bucket`, 64-pixel steps), as the executor takes it.
const STAGE: (i32, i32) = (128, 128);

// One bucket (layers.rs LAYER_BUCKET) each way: the storage of a stage whose
// regions reach no further.
const ONE_BUCKET: (i32, i32) = (64, 64);

// A blur sigma that halves its content twice (above twice BLUR_SIGMA_MAX,
// at most four times it), a ladder shape other than SIGMA's.
const HUGE_SIGMA: f32 = 9.0;

// The perspective coefficient (m14) that puts a rect's far corners behind
// the eye: w' = 1 - x / 10, at or below zero from x = 10 on.
const PERSPECTIVE: f32 = -0.1;

// A backdrop blur sigma large enough to halve once (above BLUR_SIGMA_MAX,
// at most twice it).
const LARGE_SIGMA: f32 = 6.0;

// A gray color matrix, a backdrop's effect without a blur: each output
// channel a third of each input's, alpha kept.
#[rustfmt::skip]
const GRAY: [f32; 20] = [
  THIRD, THIRD, THIRD, 0.0, 0.0,
  THIRD, THIRD, THIRD, 0.0, 0.0,
  THIRD, THIRD, THIRD, 0.0, 0.0,
  0.0, 0.0, 0.0, 1.0, 0.0,
];
// One third: GRAY's coefficient, the mean of the three color channels.
const THIRD: f32 = 1.0 / 3.0;

// A region of the atlas numbered `atlas` at `offset`.
fn region(atlas: usize, offset: (i32, i32)) -> Place {
  Place::Region { atlas, offset }
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
  Rect::new(Point::new(x, y), Size::new(w, h))
}

fn paint(alpha: f32) -> Paint {
  let mut paint = Paint::default();
  paint.set_color(Color::new_srgba(1.0, 0.0, 0.0, alpha));
  paint
}

fn walked(b: DisplayListBuilder) -> Walked {
  let list = b.build().expect("a builder always builds a list");
  walk(&list, ISize::new(TARGET as i64, TARGET as i64), &mut RampTable::new())
}

fn programs(out: &Walked) -> Vec<BatchProgram> {
  out.batches.iter().map(|b| b.program).collect()
}

// The schedule of `out` under `options`.
fn scheduled(out: &Walked, options: Options) -> Schedule {
  schedule(&out.batches, &out.layers, &|i| out.batch_bounds(i), options)
}

// The options the executor takes: drawing ahead with `ahead`, atlases of
// ATLAS when `atlas`, the backdrop panes grouped with `group`, a backdrop
// group's first stage STAGE in size.
fn options(ahead: bool, atlas: bool, group: bool) -> Options {
  Options { ahead, atlas: atlas.then_some(ATLAS), group, target: STAGE }
}

// The steps with every layer in storage of its own (no atlas).
fn steps(out: &Walked, ahead: bool) -> Vec<Step> {
  scheduled(out, options(ahead, false, false)).steps
}

// The steps with the drawn-ahead layers packed into atlases of ATLAS.
fn atlased(out: &Walked) -> Vec<Step> {
  scheduled(out, options(true, true, false)).steps
}

// A group fading two overlapping rects at (x, y): overlapping, so its alpha
// cannot fold and it draws as a layer.
fn group(b: &mut DisplayListBuilder, x: f32, y: f32) {
  b.save_layer(&Rect::zero(), Some(&paint(HALF)));
  b.draw_rect(&rect(x, y, 10.0, 10.0), &paint(1.0)).draw_rect(&rect(x + 5.0, y + 5.0, 10.0, 10.0), &paint(1.0));
  b.restore();
}

// A rect, a group, a rect and a group: the target's pass draws its two rects
// and the two composites; the groups draw before it.
fn two_groups() -> Walked {
  let mut b = DisplayListBuilder::new(None);
  b.draw_rect(&rect(0.0, 0.0, 5.0, 5.0), &paint(1.0));
  group(&mut b, 10.0, 10.0);
  b.draw_rect(&rect(50.0, 0.0, 5.0, 5.0), &paint(1.0));
  group(&mut b, 60.0, 60.0);
  walked(b)
}

#[test]
fn layers_draw_ahead_of_the_target_and_composite_in_place() {
  let out = two_groups();
  assert_eq!(programs(&out), [Fill, LayerBegin, Fill, LayerEnd, Fill, LayerBegin, Fill, LayerEnd]);
  assert_eq!(
    steps(&out, true),
    [
      Open(1, Own),
      Batch(2),
      Close(3, Own),
      Open(5, Own),
      Batch(6),
      Close(7, Own),
      Target,
      Batch(0),
      Composite(3),
      Batch(4),
      Composite(7),
    ]
  );
  let r = report(&out);
  assert_eq!((r.layers, r.layers_ahead), (2, 2));
  assert_eq!(layer_passes(&steps(&out, true)), 2, "a pass per layer without an atlas");
}

#[test]
fn the_layers_of_one_level_share_an_atlas_pass() {
  let out = two_groups();
  // Both groups are 15 by 15 device pixels: side by side in one atlas.
  let (first, second) = (region(0, (0, 0)), region(0, (15, 0)));
  assert_eq!(
    atlased(&out),
    [
      AtlasBegin { atlas: 0, size: ATLAS },
      Open(1, first),
      Batch(2),
      Close(3, first),
      Open(5, second),
      Batch(6),
      Close(7, second),
      AtlasEnd(0),
      Target,
      Batch(0),
      Composite(3),
      Batch(4),
      Composite(7),
    ]
  );
  assert_eq!(layer_passes(&atlased(&out)), 1);
}

#[test]
fn without_drawing_ahead_the_walk_order_stands() {
  let out = two_groups();
  assert_eq!(
    steps(&out, false),
    [
      Target,
      Batch(0),
      Open(1, Own),
      Batch(2),
      Close(3, Own),
      Composite(3),
      Batch(4),
      Open(5, Own),
      Batch(6),
      Close(7, Own),
      Composite(7),
    ]
  );
}

#[test]
fn a_layer_inside_a_layer_draws_before_it() {
  let mut b = DisplayListBuilder::new(None);
  b.save_layer(&Rect::zero(), Some(&paint(HALF)));
  group(&mut b, 10.0, 10.0);
  b.draw_rect(&rect(60.0, 60.0, 10.0, 10.0), &paint(1.0));
  b.restore();
  let out = walked(b);
  assert_eq!(programs(&out), [LayerBegin, LayerBegin, Fill, LayerEnd, Fill, LayerEnd]);
  assert_eq!(
    steps(&out, true),
    [Open(1, Own), Batch(2), Close(3, Own), Open(0, Own), Composite(3), Batch(4), Close(5, Own), Target, Composite(5)]
  );
  // Atlased, the inner level's atlas is drawn whole before the outer
  // level's, which samples it: each level its own atlas.
  let (inner, outer) = (region(0, (0, 0)), region(1, (0, 0)));
  assert_eq!(
    atlased(&out),
    [
      AtlasBegin { atlas: 0, size: ATLAS },
      Open(1, inner),
      Batch(2),
      Close(3, inner),
      AtlasEnd(0),
      AtlasBegin { atlas: 1, size: ATLAS },
      Open(0, outer),
      Composite(3),
      Batch(4),
      Close(5, outer),
      AtlasEnd(1),
      Target,
      Composite(5),
    ]
  );
  assert_eq!(layer_passes(&atlased(&out)), 2);
}

#[test]
fn a_blurred_layer_keeps_storage_of_its_own_beside_the_atlas() {
  let mut b = DisplayListBuilder::new(None);
  group(&mut b, 10.0, 10.0);
  let blur = ImageFilter::gaussian_blur(SIGMA, SIGMA, TileMode::Decal);
  let mut blurred = paint(1.0);
  blurred.set_image_filter(&blur);
  b.save_layer(&Rect::zero(), Some(&blurred));
  b.draw_rect(&rect(50.0, 50.0, 10.0, 10.0), &paint(1.0));
  b.restore();
  let out = walked(b);
  assert_eq!(programs(&out), [LayerBegin, Fill, LayerEnd, LayerBegin, Fill, LayerEnd]);
  assert!(out.layers[out.batches[3].start].blur.is_some());
  // The blurred layer first, in its own storage; then the group's atlas.
  let first = region(0, (0, 0));
  assert_eq!(
    atlased(&out),
    [
      Open(3, Own),
      Batch(4),
      Close(5, Own),
      AtlasBegin { atlas: 0, size: ATLAS },
      Open(0, first),
      Batch(1),
      Close(2, first),
      AtlasEnd(0),
      Target,
      Composite(2),
      Composite(5),
    ]
  );
  assert_eq!(layer_passes(&atlased(&out)), 2);
}

#[test]
fn packing_fills_rows_then_atlases() {
  // Three regions along a row of 100: 40, 40, then 40 does not fit beside
  // them and starts a row above, as tall as the tallest below (30).
  let placed = pack(&[(40, 20), (40, 30), (40, 10)], (100, 100));
  assert_eq!(
    placed,
    [Placed { atlas: 0, offset: (0, 0) }, Placed { atlas: 0, offset: (40, 0) }, Placed { atlas: 0, offset: (0, 30) }]
  );
  // Rows that do not fit above move to the next atlas.
  let placed = pack(&[(100, 60), (100, 60), (50, 50)], (100, 100));
  assert_eq!(
    placed,
    [Placed { atlas: 0, offset: (0, 0) }, Placed { atlas: 1, offset: (0, 0) }, Placed { atlas: 2, offset: (0, 0) }]
  );
  // A region as large as the atlas takes it alone.
  assert_eq!(
    pack(&[(100, 100), (10, 10)], (100, 100)),
    [Placed { atlas: 0, offset: (0, 0) }, Placed { atlas: 1, offset: (0, 0) }]
  );
}

#[test]
fn a_backdrop_pane_with_content_fills_its_region_and_a_group_inside_it_draws_ahead() {
  let mut b = DisplayListBuilder::new(None);
  b.draw_rect(&rect(0.0, 0.0, 50.0, 50.0), &paint(1.0));
  let blur = ImageFilter::gaussian_blur(SIGMA, SIGMA, TileMode::Clamp);
  b.save_backdrop_layer(&rect(5.0, 5.0, 40.0, 40.0), None, Some(&blur));
  group(&mut b, 10.0, 10.0);
  b.restore();
  let out = walked(b);
  assert_eq!(programs(&out), [Fill, LayerBegin, LayerBegin, Fill, LayerEnd, LayerEnd]);
  let pane = out.batches[1].start;
  assert!(out.layers[pane].backdrop);
  // The pane has content (the group's composite): its capture is copied
  // into a region of a first stage, its content drawn over it there, then
  // a pass per axis (sigma 2: no halving). Each stage takes the bucket of
  // its one 40 by 40 region.
  let filled = region(0, (0, 0));
  assert_eq!(
    steps(&out, true),
    [
      Open(2, Own),
      Batch(3),
      Close(4, Own),
      Target,
      Batch(0),
      Capture(0),
      AtlasBegin { atlas: 0, size: ONE_BUCKET },
      Open(1, filled),
      Composite(4),
      Close(5, filled),
      AtlasEnd(0),
      Blur(0),
      Composite(5),
    ]
  );
  let r = report(&out);
  assert_eq!((r.layers, r.layers_ahead), (2, 1), "the backdrop reads the target: it draws in place");
  // The group inside the backdrop is at the second nesting level: its atlas
  // is drawn ahead, numbered after the pane's stages.
  let inner = region(3, (0, 0));
  let sched = scheduled(&out, options(true, true, false));
  assert_eq!(
    sched.steps,
    [
      AtlasBegin { atlas: 3, size: ATLAS },
      Open(2, inner),
      Batch(3),
      Close(4, inner),
      AtlasEnd(3),
      Target,
      Batch(0),
      Capture(0),
      AtlasBegin { atlas: 0, size: ONE_BUCKET },
      Open(1, filled),
      Composite(4),
      Close(5, filled),
      AtlasEnd(0),
      Blur(0),
      Composite(5)
    ]
  );
  let corner = vec![Placed { atlas: 0, offset: (0, 0) }];
  assert_eq!(
    sched.groups,
    [BackdropGroup {
      panes: vec![pane],
      begins: vec![1],
      fill: true,
      stages: (0..3).map(|atlas| Stage { atlas, size: ONE_BUCKET, regions: corner.clone() }).collect(),
    }]
  );
  assert_eq!(layer_passes(&sched.steps), 2, "the inner atlas and the pane's first stage");
  assert_eq!(blur_passes(&sched, &out.batches, &out.layers), 3, "the first stage and a pass per axis");
  assert_eq!(atlas_sizes(&sched), [ONE_BUCKET, ONE_BUCKET, ONE_BUCKET, ATLAS]);
  // The composite samples the last stage's region.
  assert_eq!(places(&sched, &out.batches, out.layers.len())[pane], region(2, (0, 0)));
}

#[test]
fn a_backdrop_pane_with_no_blur_composites_its_first_stage() {
  let mut paint = Paint::default();
  paint.set_color_filter(&ColorFilter::matrix(&ColorMatrix { m: GRAY }));
  let mut b = DisplayListBuilder::new(None);
  b.save_backdrop_layer(&rect(10.0, 10.0, 30.0, 20.0), Some(&paint), None).restore();
  let out = walked(b);
  assert_eq!(programs(&out), [LayerBegin, LayerEnd]);
  assert!(out.layers[0].matrix.is_some() && out.layers[0].blur.is_none());
  // No blur stage reads the capture, so it is copied into the first stage,
  // and the composite samples it there.
  let first = region(0, (0, 0));
  let sched = scheduled(&out, options(true, true, false));
  assert_eq!(
    sched.steps,
    [
      Target,
      Capture(0),
      AtlasBegin { atlas: 0, size: ONE_BUCKET },
      Open(0, first),
      Close(1, first),
      AtlasEnd(0),
      Blur(0),
      Composite(1)
    ]
  );
  assert!(sched.groups[0].fill);
  assert_eq!(sched.groups[0].stages.len(), 1);
  assert_eq!(places(&sched, &out.batches, out.layers.len())[0], first);
  assert_eq!(layer_passes(&sched.steps), 1);
  assert_eq!(blur_passes(&sched, &out.batches, &out.layers), 1);
}

#[test]
fn ungrouped_panes_capture_and_blur_one_by_one() {
  let blur = ImageFilter::gaussian_blur(LARGE_SIGMA, LARGE_SIGMA, TileMode::Clamp);
  let mut b = DisplayListBuilder::new(None);
  b.draw_rect(&rect(0.0, 0.0, 5.0, 5.0), &paint(1.0));
  b.save_backdrop_layer(&rect(10.0, 10.0, 30.0, 20.0), None, Some(&blur)).restore();
  b.draw_rect(&rect(15.0, 15.0, 5.0, 5.0), &paint(1.0));
  b.save_backdrop_layer(&rect(50.0, 50.0, 40.0, 30.0), None, Some(&blur)).restore();
  let out = walked(b);
  assert_eq!(programs(&out), [Fill, LayerBegin, LayerEnd, Fill, LayerBegin, LayerEnd]);
  // Neither pane has content: each one's blur reads its capture from the
  // scratch, a halving and a pass per axis, no first stage.
  let sched = scheduled(&out, options(true, true, false));
  assert_eq!(
    sched.steps,
    [Target, Batch(0), Capture(0), Blur(0), Composite(2), Batch(3), Capture(1), Blur(1), Composite(5)]
  );
  let corner = vec![Placed { atlas: 0, offset: (0, 0) }];
  let stages = |from: usize| (from..from + 3).map(|atlas| Stage { atlas, size: ONE_BUCKET, regions: corner.clone() });
  assert_eq!(
    sched.groups,
    [
      BackdropGroup { panes: vec![0], begins: vec![1], fill: false, stages: stages(0).collect() },
      BackdropGroup { panes: vec![1], begins: vec![4], fill: false, stages: stages(3).collect() },
    ]
  );
  assert_eq!(sched.groups.len(), 2, "a capture per pane");
  assert_eq!(layer_passes(&sched.steps), 0);
  assert_eq!(blur_passes(&sched, &out.batches, &out.layers), 6);
  let placed = places(&sched, &out.batches, out.layers.len());
  assert_eq!(placed, [region(2, (0, 0)), region(5, (0, 0))]);
}

#[test]
fn an_empty_layer_drops_out_with_its_content() {
  // A stencil clip inside keeps the layer from folding; the rect lies
  // outside it, so nothing of the layer shows.
  let c = TARGET / 2.0;
  let rotated = Matrix::translation(-c, -c, 0.0)
    .then(&Matrix::rotation(0.0, 0.0, 1.0, euclid::Angle::degrees(DEGREES)))
    .then(&Matrix::translation(c, c, 0.0));
  let mut b = DisplayListBuilder::new(None);
  b.draw_rect(&rect(0.0, 0.0, 5.0, 5.0), &paint(1.0));
  b.save_layer(&Rect::zero(), Some(&paint(HALF)));
  b.save().transform(&rotated).clip_rect(&rect(30.0, 30.0, 20.0, 20.0), ClipOperation::Intersect);
  b.transform(&rotated.inverse().expect("a rotation inverts"));
  b.draw_rect(&rect(80.0, 80.0, 10.0, 10.0), &paint(1.0));
  b.restore();
  b.restore();
  let out = walked(b);
  assert!(out.layers[0].rect.is_empty());
  assert_eq!(steps(&out, true), [Target, Batch(0)]);
}

// A frosted pane at `r` with a gaussian blur of `sigma`, no content.
fn pane(b: &mut DisplayListBuilder, r: Rect, sigma: f32) {
  let blur = ImageFilter::gaussian_blur(sigma, sigma, TileMode::Clamp);
  b.save_backdrop_layer(&r, None, Some(&blur)).restore();
}

// A pane with a gray color matrix and no blur at `r`: its group fills a
// first stage and has no blur stage.
fn gray_pane(b: &mut DisplayListBuilder, r: Rect) {
  let mut paint = Paint::default();
  paint.set_color_filter(&ColorFilter::matrix(&ColorMatrix { m: GRAY }));
  b.save_backdrop_layer(&r, Some(&paint), None).restore();
}

// The schedule with the panes grouped, as the executor makes it.
fn grouped(out: &Walked) -> Schedule {
  scheduled(out, options(true, true, true))
}

fn ibox(x0: i32, y0: i32, x1: i32, y1: i32) -> Box2D<i32> {
  Box2D::new(Point2D::new(x0, y0), Point2D::new(x1, y1))
}

#[test]
fn disjoint_panes_capture_once_and_share_their_blur_passes() {
  let mut b = DisplayListBuilder::new(None);
  b.draw_rect(&rect(0.0, 0.0, 5.0, 5.0), &paint(1.0));
  pane(&mut b, rect(10.0, 10.0, 30.0, 20.0), LARGE_SIGMA);
  // The first pane's own content, drawn after its composite inside its box.
  b.draw_rect(&rect(15.0, 15.0, 5.0, 5.0), &paint(1.0));
  b.draw_rect(&rect(25.0, 15.0, 5.0, 5.0), &paint(1.0));
  pane(&mut b, rect(50.0, 50.0, 40.0, 30.0), LARGE_SIGMA);
  let out = walked(b);
  assert_eq!(programs(&out), [Fill, LayerBegin, LayerEnd, Fill, LayerBegin, LayerEnd]);
  assert_eq!(out.batch_bounds(3), Some(ibox(15, 15, 30, 20)), "both rects share a batch");
  let sched = grouped(&out);
  assert_eq!(sched.steps, [Target, Batch(0), Capture(0), Blur(0), Composite(2), Batch(3), Composite(5)]);
  // One halving (15 by 10 and 20 by 15 side by side), then a pass per axis.
  let regions = vec![Placed { atlas: 0, offset: (0, 0) }, Placed { atlas: 0, offset: (15, 0) }];
  assert_eq!(
    sched.groups,
    [BackdropGroup {
      panes: vec![0, 1],
      begins: vec![1, 4],
      fill: false,
      stages: (0..3).map(|atlas| Stage { atlas, size: ONE_BUCKET, regions: regions.clone() }).collect(),
    }]
  );
  assert_eq!(sched.groups.len(), 1, "one capture");
  assert_eq!(blur_passes(&sched, &out.batches, &out.layers), 3);
  assert_eq!(layer_passes(&sched.steps), 0);
  assert_eq!(places(&sched, &out.batches, out.layers.len()), [region(2, (0, 0)), region(2, (15, 0))]);
}

#[test]
fn a_write_under_the_next_pane_splits_the_group() {
  let first = rect(10.0, 10.0, 30.0, 20.0);
  let second = rect(50.0, 50.0, 40.0, 30.0);
  let mut b = DisplayListBuilder::new(None);
  pane(&mut b, first, LARGE_SIGMA);
  b.draw_rect(&rect(60.0, 60.0, 5.0, 5.0), &paint(1.0));
  pane(&mut b, second, LARGE_SIGMA);
  let out = walked(b);
  assert_eq!(programs(&out), [LayerBegin, LayerEnd, Fill, LayerBegin, LayerEnd]);
  // The rect lies under the second pane: its capture must follow it.
  let sched = grouped(&out);
  assert_eq!(sched.steps, [Target, Capture(0), Blur(0), Composite(1), Batch(2), Capture(1), Blur(1), Composite(4)]);
  assert_eq!(sched.groups.len(), 2);
  // A rect with a corner behind the eye has no box: it counts as written
  // everywhere.
  let mut b = DisplayListBuilder::new(None);
  pane(&mut b, first, LARGE_SIGMA);
  let mut m = Matrix::identity();
  m.m14 = PERSPECTIVE;
  b.save().transform(&m).draw_rect(&rect(0.0, 0.0, 20.0, 5.0), &paint(1.0)).restore();
  pane(&mut b, second, LARGE_SIGMA);
  let out = walked(b);
  assert_eq!(programs(&out), [LayerBegin, LayerEnd, Fill, LayerBegin, LayerEnd]);
  assert_eq!(out.batch_bounds(2), None);
  let sched = grouped(&out);
  assert_eq!(sched.steps, [Target, Capture(0), Blur(0), Composite(1), Batch(2), Capture(1), Blur(1), Composite(4)]);
}

#[test]
fn overlapping_panes_capture_after_each_other() {
  let mut b = DisplayListBuilder::new(None);
  pane(&mut b, rect(10.0, 10.0, 40.0, 40.0), LARGE_SIGMA);
  pane(&mut b, rect(30.0, 30.0, 40.0, 40.0), LARGE_SIGMA);
  let out = walked(b);
  // The second pane reads the first one's composite: its capture comes
  // after it.
  let sched = grouped(&out);
  assert_eq!(sched.steps, [Target, Capture(0), Blur(0), Composite(1), Capture(1), Blur(1), Composite(3)]);
  assert_eq!(blur_passes(&sched, &out.batches, &out.layers), 6);
}

#[test]
fn panes_of_another_blur_shape_split_the_group() {
  let mut b = DisplayListBuilder::new(None);
  pane(&mut b, rect(0.0, 0.0, 30.0, 30.0), SIGMA);
  pane(&mut b, rect(40.0, 0.0, 30.0, 30.0), SIGMA);
  pane(&mut b, rect(0.0, 40.0, 30.0, 30.0), HUGE_SIGMA);
  let out = walked(b);
  let sched = grouped(&out);
  assert_eq!(sched.steps, [Target, Capture(0), Blur(0), Composite(1), Composite(3), Capture(1), Blur(1), Composite(5)]);
  assert_eq!(sched.groups[0].panes, [0, 1]);
  assert_eq!(sched.groups[1].panes, [2]);
  // Sigma 2: a pass per axis; sigma 9: two halvings and a pass per axis.
  assert_eq!(sched.groups[0].stages.len(), 2);
  assert_eq!(sched.groups[1].stages.len(), 4);
}

#[test]
fn a_stage_whose_regions_do_not_fit_spills_into_more_passes() {
  // Halved once: 15 by 45, 35 by 5 and 35 by 20 in the 64 by 64 the stage
  // packs into. The first two share a row 45 high, the third does not fit
  // beside them, nor above them (45 + 20 > 64): a second storage.
  let mut b = DisplayListBuilder::new(None);
  pane(&mut b, rect(0.0, 0.0, 30.0, 90.0), LARGE_SIGMA);
  pane(&mut b, rect(30.0, 0.0, 70.0, 10.0), LARGE_SIGMA);
  pane(&mut b, rect(30.0, 15.0, 70.0, 40.0), LARGE_SIGMA);
  let out = walked(b);
  let sched = grouped(&out);
  assert_eq!(sched.groups.len(), 1, "the panes do not overlap: one capture");
  let regions = vec![
    Placed { atlas: 0, offset: (0, 0) },
    Placed { atlas: 0, offset: (15, 0) },
    Placed { atlas: 1, offset: (0, 0) },
  ];
  let stages: Vec<Stage> = (0..3).map(|k| Stage { atlas: 2 * k, size: ONE_BUCKET, regions: regions.clone() }).collect();
  assert_eq!(sched.groups[0].stages, stages);
  assert_eq!(blur_passes(&sched, &out.batches, &out.layers), 6, "two storages a stage");
  assert_eq!(atlas_sizes(&sched), [ONE_BUCKET; 6]);
  assert_eq!(
    places(&sched, &out.batches, out.layers.len()),
    [region(4, (0, 0)), region(4, (15, 0)), region(5, (0, 0))]
  );
}

#[test]
fn a_stage_takes_the_bucket_of_what_its_regions_reach() {
  let mut b = DisplayListBuilder::new(None);
  gray_pane(&mut b, rect(10.0, 10.0, 30.0, 20.0));
  gray_pane(&mut b, rect(50.0, 50.0, 40.0, 30.0));
  let out = walked(b);
  // Side by side, the regions reach 70 by 30: two buckets wide, one high,
  // not the target's bucket the stage packs into.
  let sched = grouped(&out);
  let (first, second) = (region(0, (0, 0)), region(0, (30, 0)));
  let size = (2 * ONE_BUCKET.0, ONE_BUCKET.1);
  assert_eq!(
    sched.steps,
    [
      Target,
      Capture(0),
      AtlasBegin { atlas: 0, size },
      Open(0, first),
      Close(1, first),
      Open(2, second),
      Close(3, second),
      AtlasEnd(0),
      Blur(0),
      Composite(1),
      Composite(3),
    ]
  );
  assert_ne!(size, STAGE);
  assert_eq!(atlas_sizes(&sched), [size]);
  assert_eq!(layer_passes(&sched.steps), 1);
  assert_eq!(blur_passes(&sched, &out.batches, &out.layers), 1);
}

#[test]
fn a_pane_whose_content_captures_is_the_last_of_its_group() {
  let mut b = DisplayListBuilder::new(None);
  let blur = ImageFilter::gaussian_blur(SIGMA, SIGMA, TileMode::Clamp);
  b.save_backdrop_layer(&rect(0.0, 0.0, 40.0, 40.0), None, Some(&blur));
  pane(&mut b, rect(5.0, 5.0, 20.0, 20.0), SIGMA);
  b.restore();
  pane(&mut b, rect(50.0, 50.0, 40.0, 40.0), SIGMA);
  let out = walked(b);
  assert_eq!(programs(&out), [LayerBegin, LayerBegin, LayerEnd, LayerEnd, LayerBegin, LayerEnd]);
  // The inner pane's capture overwrites the scratch the second pane's fill
  // copy would read: the second pane opens a group of its own.
  let sched = grouped(&out);
  assert_eq!(sched.groups.len(), 3);
  let outer = sched.groups.iter().position(|g| g.begins == [0]).expect("the outer pane has a group");
  assert!(sched.groups[outer].fill);
  assert!(sched.groups.iter().any(|g| g.begins == [4]));
}
