// The walk the executor keeps between draws (renderer/walk.rs
// `Walked::recycle`, `walk_into`): after a draw's recycle every vector is
// empty and keeps its capacity up to RETAINED_BYTES_MAX, a vector grown
// past that is shrunk to it, and no `Arc` the walk held (a path's mesh, a
// gradient) outlives the draw in it.
use crate::prelude::*;
use crate::renderer::ramps::RampTable;
use crate::renderer::walk::{walk_into, Walked, RETAINED_BYTES_MAX};
use crate::{
  ClipOperation, Color, ColorSource, DisplayList, DisplayListBuilder, FillType, ISize, Paint, PathBuilder, Point, Rect,
  Size, TileMode,
};
use std::sync::Arc;

// The target the walks draw into, in device pixels.
const TARGET: i64 = 256;
// Rows of quads in the busy list: enough that every vector the walk fills
// has room left after it.
const ROWS: u32 = 40;
const ROW_H: f32 = 6.0;
// A path's triangle and the gradient's axis length.
const TRIANGLE: f32 = 40.0;
const AXIS: f32 = 100.0;
// An alpha below 1, so a group opens a layer.
const TRANSLUCENT: f32 = 0.5;

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
  Rect::new(Point::new(x, y), Size::new(w, h))
}

fn solid(alpha: f32) -> Paint {
  let mut paint = Paint::default();
  paint.set_color(Color::new_srgba(0.2, 0.4, 0.6, alpha));
  paint
}

fn graded() -> Paint {
  let mut paint = solid(1.0);
  paint.set_color_source(&ColorSource::linear_gradient(
    Point::zero(),
    Point::new(AXIS, 0.0),
    &[Color::new_srgba(1.0, 0.0, 0.0, 1.0), Color::new_srgba(0.0, 0.0, 1.0, 1.0)],
    &[0.0, 1.0],
    TileMode::Clamp,
    None,
  ));
  paint
}

// Quads, a stencil clip, a faded group, and a triangle filled with a
// gradient: a mesh draw holding the path's mesh and the gradient.
fn busy() -> DisplayList {
  let mut b = DisplayListBuilder::new(None);
  for row in 0..ROWS {
    b.draw_rect(&rect(0.0, row as f32 * ROW_H, TARGET as f32, ROW_H / 2.0), &solid(1.0));
  }
  b.save().clip_oval(&rect(10.0, 10.0, 100.0, 80.0), ClipOperation::Intersect);
  b.draw_rect(&rect(0.0, 0.0, 120.0, 100.0), &solid(1.0));
  b.restore();
  b.save_layer(&Rect::zero(), Some(&solid(TRANSLUCENT)));
  b.draw_rect(&rect(20.0, 20.0, 50.0, 50.0), &solid(1.0));
  b.restore();
  let mut pb = PathBuilder::default();
  pb.move_to(Point::new(0.0, 0.0)).line_to(Point::new(TRIANGLE, 0.0)).line_to(Point::new(0.0, TRIANGLE)).close();
  b.draw_path(&pb.build(FillType::NonZero), &graded());
  b.build().expect("a builder always builds a list")
}

fn size() -> ISize {
  ISize::new(TARGET, TARGET)
}

#[test]
fn after_a_draws_recycle_every_vector_is_empty_and_keeps_its_room() {
  let list = busy();
  let mut ramps = RampTable::new();
  let mut out = Walked::default();
  walk_into(&list, size(), &mut ramps, &mut out);
  assert!(!out.mesh_draws.is_empty(), "the triangle is a mesh draw");
  assert!(!out.clip_draws.is_empty(), "the oval clip is a stencil clip");
  assert!(!out.layers.is_empty(), "the faded group is a layer");
  let filled = out.vectors();
  out.recycle();
  let kept = out.vectors();
  for (i, ((_, before, size), (len, after, _))) in filled.iter().zip(&kept).enumerate() {
    assert_eq!(*len, 0, "vector {i} is empty after the recycle");
    assert_eq!(after, before, "vector {i} keeps its capacity");
    assert!(after * size <= RETAINED_BYTES_MAX, "vector {i} is within the ceiling");
  }
  assert!(kept[0].1 >= ROWS as usize, "the instances keep their room");
  assert_eq!((out.meshes, out.tessellated, out.scissor, out.clear), (0, 0, None, None));
  // The next walk starts from the kept room: it grows nothing.
  walk_into(&list, size(), &mut ramps, &mut out);
  let again = out.vectors();
  for (i, ((_, before, _), (_, after, _))) in filled.iter().zip(&again).enumerate() {
    assert_eq!(after, before, "vector {i} did not grow on the second walk");
  }
}

#[test]
fn a_vector_grown_past_the_ceiling_is_shrunk_to_it() {
  let mut out = Walked::default();
  walk_into(&busy(), size(), &mut RampTable::new(), &mut out);
  let instance = out.vectors()[0].2;
  let past = RETAINED_BYTES_MAX / instance * 2;
  out.instances.reserve(past);
  assert!(out.instances.capacity() * instance > RETAINED_BYTES_MAX);
  out.recycle();
  let (len, capacity, _) = out.vectors()[0];
  assert_eq!(len, 0);
  assert!(capacity * instance <= RETAINED_BYTES_MAX, "{capacity} instances kept, over the ceiling");
}

#[test]
fn no_arc_the_walk_held_outlives_its_recycle() {
  let list = busy();
  let mut ramps = RampTable::new();
  let mut out = Walked::default();
  walk_into(&list, size(), &mut ramps, &mut out);
  let draw = out.mesh_draws.first().expect("the triangle's mesh draw");
  let mesh = draw.mesh.clone();
  let gradient = draw.gradient.as_ref().expect("the triangle's gradient").gradient.clone();
  let held = |out: &Walked| {
    let meshes = out.mesh_draws.iter().filter(|d| Arc::ptr_eq(&d.mesh, &mesh)).count();
    let gradients = out
      .mesh_draws
      .iter()
      .filter(|d| d.gradient.as_ref().is_some_and(|g| Arc::ptr_eq(&g.gradient, &gradient)))
      .count();
    (meshes, gradients)
  };
  let (meshes, gradients) = held(&out);
  assert!(meshes > 0 && gradients > 0);
  let (mesh_count, gradient_count) = (Arc::strong_count(&mesh), Arc::strong_count(&gradient));
  out.recycle();
  assert_eq!(Arc::strong_count(&mesh), mesh_count - meshes, "the walk's mesh references are gone");
  assert_eq!(Arc::strong_count(&gradient), gradient_count - gradients, "the walk's gradient references are gone");
  // What is left is the list's and the ramp table's, never the walk's.
  drop(list);
  drop(ramps);
  assert_eq!(Arc::strong_count(&gradient), 1, "only the test's own gradient reference is left");
  assert_eq!(Arc::strong_count(&mesh), 1, "only the test's own mesh reference is left");
}
