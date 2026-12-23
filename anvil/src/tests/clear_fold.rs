// The clear fold (renderer/walk.rs `clear_color`): an opaque plain rect
// fill that covers the whole target as the walk's first draw becomes the
// target's clear color (`Walked::clear`) and emits no instance; everything
// else draws as before. The decision only: the pixels of the fold and of
// the unfolded frame are compared by alloy's GL test
// (alloy/tests/clear_fold.rs).
use crate::prelude::*;
use crate::renderer::ramps::RampTable;
use crate::renderer::walk::{walk, Walked};
use crate::{
  BlendMode, ClipOperation, Color, ColorSource, DisplayListBuilder, DrawStyle, ISize, Matrix, Paint, Point, Rect,
};
use crate::{RoundingRadii, Size, TileMode};
use euclid::default::Box2D;

// The target every walk here draws into, in device pixels.
const TARGET_W: f32 = 320.0;
const TARGET_H: f32 = 200.0;
// The content drawn after the background: a small rect inside the target.
const CONTENT: [f32; 4] = [40.0, 30.0, 50.0, 20.0];
// An alpha below 1, and a scale that maps a smaller rect over the target.
const TRANSLUCENT: f32 = 0.5;
const SCALE: f32 = 2.0;
// A rect edge short of the target's by less than the walk's tolerance:
// the float noise of a logical size scaled to device pixels.
const NOISE: f32 = 1.0 / 256.0;
// The rounded clip's corner radius, and a stroke width.
const RADIUS: f32 = 12.0;
const STROKE: f32 = 2.0;
// A rotation that maps an axis-aligned square onto one, degrees.
const QUARTER_TURN: f32 = 90.0;

fn rect(r: [f32; 4]) -> Rect {
  Rect::new(Point::new(r[0], r[1]), Size::new(r[2], r[3]))
}

fn target() -> Rect {
  rect([0.0, 0.0, TARGET_W, TARGET_H])
}

fn paint(alpha: f32) -> Paint {
  let mut paint = Paint::default();
  paint.set_color(Color::new_srgba(0.25, 0.5, 0.75, alpha));
  paint
}

fn opaque() -> Paint {
  paint(1.0)
}

fn walked(build: impl FnOnce(&mut DisplayListBuilder)) -> Walked {
  let mut b = DisplayListBuilder::new(None);
  build(&mut b);
  b.draw_rect(&rect(CONTENT), &opaque());
  walk(
    &b.build().expect("a builder always builds a list"),
    ISize::new(TARGET_W as i64, TARGET_H as i64),
    &mut RampTable::new(),
  )
}

// The walk folded its background: the clear color, no instance for it, the
// content alone drawn, the scissor the whole target.
fn assert_folded(out: &Walked) {
  assert_eq!(out.clear, Some([0.25, 0.5, 0.75, 1.0]));
  assert_eq!(out.instances.len(), 1, "the content alone");
  assert_eq!(out.instances[0].rect, CONTENT);
  assert_eq!(out.scissor, Some(Box2D::from_size(euclid::default::Size2D::new(TARGET_W as i32, TARGET_H as i32))));
}

// The walk drew its background as an instance, before the content.
fn assert_drawn(out: &Walked) {
  assert_eq!(out.clear, None);
  assert!(out.instances.len() >= 2, "the background and the content: {}", out.instances.len());
}

#[test]
fn an_opaque_rect_over_the_target_as_the_first_draw_is_the_clear() {
  assert_folded(&walked(|b| {
    b.draw_rect(&target(), &opaque());
  }));
}

#[test]
fn a_rect_past_the_target_or_short_of_it_by_float_noise_is_the_clear() {
  assert_folded(&walked(|b| {
    b.draw_rect(&rect([-10.0, -10.0, TARGET_W + 20.0, TARGET_H + 20.0]), &opaque());
  }));
  assert_folded(&walked(|b| {
    b.draw_rect(&rect([NOISE, NOISE, TARGET_W - 2.0 * NOISE, TARGET_H - 2.0 * NOISE]), &opaque());
  }));
}

#[test]
fn a_save_a_transform_and_a_clip_that_keep_the_target_before_it_change_nothing() {
  assert_folded(&walked(|b| {
    b.save().clip_rect(&target(), ClipOperation::Intersect).scale(SCALE, SCALE);
    b.draw_rect(&rect([0.0, 0.0, TARGET_W / SCALE, TARGET_H / SCALE]), &opaque());
    b.restore();
  }));
  // A translate that leaves the rect over the target.
  assert_folded(&walked(|b| {
    b.save().translate(-5.0, -5.0);
    b.draw_rect(&rect([0.0, 0.0, TARGET_W + 10.0, TARGET_H + 10.0]), &opaque());
    b.restore();
  }));
}

#[test]
fn an_alpha_below_one_is_drawn() {
  assert_drawn(&walked(|b| {
    b.draw_rect(&target(), &paint(TRANSLUCENT));
  }));
}

#[test]
fn a_color_with_a_channel_that_is_not_finite_is_not_the_clear() {
  for channel in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
    let mut odd = Paint::default();
    odd.set_color(Color::new_srgba(channel, 0.5, 0.75, 1.0));
    let out = walked(|b| {
      b.draw_rect(&target(), &odd);
    });
    assert_eq!(out.clear, None, "a red channel of {channel}");
  }
}

#[test]
fn a_blend_mode_other_than_source_over_is_drawn() {
  for mode in [BlendMode::Source, BlendMode::Multiply, BlendMode::Screen, BlendMode::Xor] {
    let mut blended = opaque();
    blended.set_blend_mode(mode);
    let out = walked(|b| {
      b.draw_rect(&target(), &blended);
    });
    assert_eq!(out.clear, None, "{mode:?}");
  }
}

#[test]
fn a_rect_a_pixel_short_of_the_target_is_drawn() {
  assert_drawn(&walked(|b| {
    b.draw_rect(&rect([0.0, 0.0, TARGET_W - 1.0, TARGET_H]), &opaque());
  }));
  assert_drawn(&walked(|b| {
    b.draw_rect(&rect([0.0, 1.0, TARGET_W, TARGET_H - 1.0]), &opaque());
  }));
}

#[test]
fn a_clip_inside_the_target_is_drawn() {
  assert_drawn(&walked(|b| {
    b.save().clip_rect(&rect([0.0, 0.0, TARGET_W, TARGET_H - 1.0]), ClipOperation::Intersect);
    b.draw_rect(&target(), &opaque());
    b.restore();
  }));
}

#[test]
fn a_rounded_clip_or_a_stencil_clip_is_drawn() {
  assert_drawn(&walked(|b| {
    b.save().clip_rounded_rect(&target(), &RoundingRadii::circular([RADIUS; 4]), ClipOperation::Intersect);
    b.draw_rect(&target(), &opaque());
    b.restore();
  }));
  assert_drawn(&walked(|b| {
    b.save().clip_oval(&target(), ClipOperation::Intersect);
    b.draw_rect(&target(), &opaque());
    b.restore();
  }));
}

#[test]
fn a_draw_before_it_is_drawn() {
  let out = walked(|b| {
    b.draw_rect(&rect([0.0, 0.0, 10.0, 10.0]), &opaque());
    b.draw_rect(&target(), &opaque());
  });
  assert_eq!(out.clear, None);
  assert_eq!(out.instances.len(), 3);
}

#[test]
fn only_the_first_of_two_is_the_clear() {
  let out = walked(|b| {
    b.draw_rect(&target(), &opaque());
    b.draw_rect(&target(), &opaque());
  });
  assert_eq!(out.clear, Some([0.25, 0.5, 0.75, 1.0]));
  assert_eq!(out.instances.len(), 2, "the second background and the content");
}

#[test]
fn inside_a_layer_it_is_drawn() {
  let mut layer = Paint::default();
  layer.set_color(Color::new_srgba(0.0, 0.0, 0.0, TRANSLUCENT));
  assert_drawn(&walked(|b| {
    b.save_layer(&Rect::zero(), Some(&layer));
    b.draw_rect(&target(), &opaque());
    b.restore();
  }));
}

#[test]
fn a_rotation_a_stroke_corners_or_a_gradient_is_drawn() {
  // A quarter turn about the target's center would map a square over it,
  // but the walk takes only an axis-aligned map.
  assert_drawn(&walked(|b| {
    let quarter = Matrix::rotation(0.0, 0.0, 1.0, euclid::Angle::degrees(QUARTER_TURN));
    b.save().translate(TARGET_W / 2.0, TARGET_H / 2.0).transform(&quarter);
    b.draw_rect(&rect([-TARGET_W, -TARGET_W, 2.0 * TARGET_W, 2.0 * TARGET_W]), &opaque());
    b.restore();
  }));
  let mut stroked = opaque();
  stroked.set_draw_style(DrawStyle::Stroke).set_stroke_width(STROKE);
  assert_drawn(&walked(|b| {
    b.draw_rect(&target(), &stroked);
  }));
  assert_drawn(&walked(|b| {
    b.draw_rounded_rect(&target(), &RoundingRadii::circular([RADIUS; 4]), &opaque());
  }));
  let mut graded = opaque();
  graded.set_color_source(&ColorSource::linear_gradient(
    Point::zero(),
    Point::new(TARGET_W, 0.0),
    &[Color::new_srgba(1.0, 0.0, 0.0, 1.0), Color::new_srgba(0.0, 0.0, 1.0, 1.0)],
    &[0.0, 1.0],
    TileMode::Clamp,
    None,
  ));
  assert_drawn(&walked(|b| {
    b.draw_rect(&target(), &graded);
  }));
}
