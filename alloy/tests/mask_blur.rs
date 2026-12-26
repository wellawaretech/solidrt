//! A mask-blurred path against the analytic shadow of the same rect, on
//! the real GL path.
//!
//! A plain rect fill under a mask blur draws as one analytic shadow
//! instance (anvil walk.rs `push_shadow`), the reference here. A path of
//! the same rect draws through an implicit layer blurred by the executor's
//! passes (anvil walk.rs `masked`), and at a sigma that would halve its
//! content (anvil blur.rs `blur_levels` at least 2) the layer draws the
//! path prescaled, straight into a grid of device pixels over 2^L. Both
//! are drawn side by side into one target and read back: a row and a
//! column through each, profile against profile, the layer's row against
//! its own column (the rect is a square), the center and the far margin.
//! The rect's edges lie off the grid's lines, so the grid's coverage of
//! them is a real resample. Then the path again under a clip that cuts its
//! layer's footprint through the blur's margin, so the composite's rows
//! cover a sub-square of the layer's image (anvil layers.rs
//! `rescale_composite`): inside the clip its pixels are the unclipped
//! path's, outside it nothing.
//!
//! Run: cargo test -p alloy --test mask_blur

mod common;

use alloy::renderer::prelude::*;
use alloy::renderer::{
  ClipOperation, Color, DisplayListBuilder, FillType, ISize, MaskFilter, Paint, PathBuilder, Point, Rect, Size,
};

// The target: two cells side by side, one per draw.
const CELL: u32 = 256;
const WIDTH: u32 = CELL * 2;
const HEIGHT: u32 = CELL;

// The square each cell draws, in the cell's own coordinates: centered on
// pixel 128, its blur's reach (3 sigma) well inside the cell, all four
// edges off the prescaled grid's lines (81 and 175, and 337 and 431 in
// the right cell, none a multiple of 4).
const SHAPE_ORIGIN: f32 = 81.0;
const SHAPE_SIDE: f32 = 94.0;

// The clipped case's clip, in the cell's own coordinates: from the cell's
// corner to 190 on both axes, 15 pixels past the square's right and bottom
// edges (inside the blur's reach of 36, so it cuts the layer's footprint,
// past the square, so it cuts none of the square), and off the grid's lines
// (446 / 4 and 190 / 4 are not whole).
const CLIP_SIDE: u32 = 190;

// The mask sigma, device pixels: it halves twice (12 to 6 to 3), so the
// path's layer draws prescaled by 4.
const SIGMA: f32 = 12.0;

// How far, in unorm8 levels, the layer may sit from the analytic shadow
// along a row. Along x the shadow program is the erf of the box
// (Abramowitz and Stegun 7.1.27, error under 5e-4, a tenth of a level).
// The layer is a different discretization of the same gaussian: its grid's
// 4x MSAA coverage of an edge off the grid's lines, two 19-tap passes cut
// at 3 sigma (the 0.27 percent of the kernel past it, under one level), and
// a 4x bilinear upsample (the linear interpolation's error on an erf edge
// of sigma 12, (4^2 / 8) times its largest curvature, under one level),
// each rounded by the resolve. Measured at most 1; two leaves a level for
// a driver's rounding.
const ROW_TOLERANCE: i32 = 2;

// The same along a column. Along y the shadow program integrates the
// gaussian numerically, SHADOW_SAMPLES (4) midpoint samples over 6 sigma
// (anvil exec.rs `shadowMask`), so its column of a square sits up to 4
// levels from its own row (measured): the reference's error, not the
// layer's, which ROW_TOLERANCE and SYMMETRY_TOLERANCE hold. Measured at
// most 4; five leaves a level for a driver's rounding.
const COLUMN_TOLERANCE: i32 = 5;

// How far the layer's row may sit from its own column through the square:
// the passes are the same per axis, and only the resolve's rounding of the
// grid's coverage may tell the axes apart.
const SYMMETRY_TOLERANCE: i32 = 1;

// How far the clipped path may sit from the unclipped one inside the clip:
// the same content, the same grid origin, the same passes and the same
// storage bucket; only the content region in it is smaller, so the rows
// (rescaled over that region) and the passes' clamp extent differ, and
// only a driver's rounding of the bilinear weights may tell them apart.
const CLIP_TOLERANCE: i32 = 1;

// The level the far margin may hold: nothing reaches it, but the resolve
// may round a near-zero tail up by one.
const MARGIN_TOLERANCE: i32 = 1;

// The refresh rate the headless (stepped) run reports; no check here reads
// the frame clock.
const FPS: u32 = 60;

const RED: Color = Color { red: 1.0, green: 0.0, blue: 0.0, alpha: 1.0 };

fn masked() -> Paint {
  let mut paint = Paint::default();
  paint.set_color(RED).set_mask_filter(&MaskFilter::blur(SIGMA));
  paint
}

// The red and the alpha at (x, y) of the target.
fn at(pixels: &[u8], x: u32, y: u32) -> (i32, i32) {
  let i = ((y * WIDTH + x) * 4) as usize;
  (pixels[i] as i32, pixels[i + 3] as i32)
}

// The larger of the red and the alpha difference of two pixels.
fn apart(a: (i32, i32), b: (i32, i32)) -> i32 {
  (a.0 - b.0).abs().max((a.1 - b.1).abs())
}

// Compare two profiles of `CELL` pixels each, `first(k)` and `second(k)`
// the k-th pixel of each, within `tolerance`. Returns the largest
// difference.
fn compare(
  pixels: &[u8],
  what: &str,
  tolerance: i32,
  first: impl Fn(u32) -> (u32, u32),
  second: impl Fn(u32) -> (u32, u32),
) -> i32 {
  let mut worst = 0;
  for k in 0..CELL {
    let ((x0, y0), (x1, y1)) = (first(k), second(k));
    let (a, b) = (at(pixels, x0, y0), at(pixels, x1, y1));
    let diff = apart(a, b);
    assert!(diff <= tolerance, "{what} at {k}: {a:?} against {b:?} (red, alpha), {diff} levels apart");
    worst = worst.max(diff);
  }
  worst
}

fn main() {
  common::fail_on_panic();
  let platform = ore::platform::Platform::init(ore::platform::PlatformConfig { app_id: "solidrt", headless: true })
    .expect("Failed to initialize the platform");
  let app = alloy::setup(
    platform,
    "mask blur probe",
    ISize::new(400, 300),
    alloy::Mode::Stepped(alloy::SteppedConfig { fps: FPS }),
  );
  app.run(|ctx, _cmd_tx, _event_rx| {
    let mut b = DisplayListBuilder::new(None);
    // The reference: the analytic shadow.
    let shape = Rect::new(Point::new(SHAPE_ORIGIN, SHAPE_ORIGIN), Size::new(SHAPE_SIDE, SHAPE_SIDE));
    b.draw_rect(&shape, &masked());
    // The same square as a path, one cell to the right: the layer blur.
    let (x0, x1) = (SHAPE_ORIGIN + CELL as f32, SHAPE_ORIGIN + SHAPE_SIDE + CELL as f32);
    let (y0, y1) = (SHAPE_ORIGIN, SHAPE_ORIGIN + SHAPE_SIDE);
    let mut pb = PathBuilder::default();
    pb.move_to(Point::new(x0, y0)).line_to(Point::new(x1, y0)).line_to(Point::new(x1, y1)).line_to(Point::new(x0, y1));
    pb.close();
    let square = pb.build(FillType::NonZero);
    b.draw_path(&square, &masked());
    let list = b.build().expect("build the display list");
    let texture = ctx.render_display_list_to_texture(&list, WIDTH, HEIGHT, true).expect("target rasterization");
    let pixels = ctx.read_texture(&texture, WIDTH, HEIGHT).expect("target readback");

    // The square's center, whole pixels: the row and the column through it
    // are the same profile of a square, mirrored on the diagonal.
    let center = (SHAPE_ORIGIN + SHAPE_SIDE / 2.0) as u32;
    let row = compare(&pixels, "row", ROW_TOLERANCE, |k| (k, center), |k| (k + CELL, center));
    println!("ok: the rows through the center match, at most {row} levels apart");
    let column = compare(&pixels, "column", COLUMN_TOLERANCE, |k| (center, k), |k| (center + CELL, k));
    println!("ok: the columns through the center match, at most {column} levels apart");
    let symmetry = compare(
      &pixels,
      "the layer's row and column",
      SYMMETRY_TOLERANCE,
      |k| (k + CELL, center),
      |k| (center + CELL, k),
    );
    println!("ok: the layer's row and column match, at most {symmetry} levels apart");

    // The center, 47 pixels (about 4 sigma) from every edge, reads opaque
    // in both.
    let (reference, path) = (at(&pixels, center, center), at(&pixels, center + CELL, center));
    assert!(reference.1 > 0 && path.1 > 0, "the center is drawn: analytic {reference:?}, layer {path:?}");
    assert!(apart(reference, path) <= ROW_TOLERANCE, "the center: analytic {reference:?}, layer {path:?}");
    println!("ok: the center matches: analytic {reference:?}, layer {path:?}");

    // The far margin, past the reach, is transparent in both.
    for (x, y) in [(1, 1), (CELL - 2, HEIGHT - 2)] {
      let (reference, path) = (at(&pixels, x, y), at(&pixels, x + CELL, y));
      assert!(
        reference.1 <= MARGIN_TOLERANCE && path.1 <= MARGIN_TOLERANCE,
        "the margin at ({x}, {y}) is transparent: analytic {reference:?}, layer {path:?}"
      );
    }
    println!("ok: the far margin is transparent in both");

    // The path under the clip, alone, in the right cell as before.
    let mut b = DisplayListBuilder::new(None);
    let side = CLIP_SIDE as f32;
    b.clip_rect(&Rect::new(Point::new(CELL as f32, 0.0), Size::new(side, side)), ClipOperation::Intersect);
    b.draw_path(&square, &masked());
    let list = b.build().expect("build the clipped display list");
    let texture = ctx.render_display_list_to_texture(&list, WIDTH, HEIGHT, true).expect("clipped rasterization");
    let clipped = ctx.read_texture(&texture, WIDTH, HEIGHT).expect("clipped readback");
    let mut worst = 0;
    for y in 0..HEIGHT {
      for x in CELL..WIDTH {
        let (cut, whole) = (at(&clipped, x, y), at(&pixels, x, y));
        if x - CELL < CLIP_SIDE && y < CLIP_SIDE {
          let diff = apart(cut, whole);
          assert!(diff <= CLIP_TOLERANCE, "inside the clip at ({x}, {y}): clipped {cut:?}, whole {whole:?}");
          worst = worst.max(diff);
        } else {
          assert_eq!(cut.1, 0, "outside the clip at ({x}, {y}): clipped {cut:?}");
        }
      }
    }
    // The clip cuts where the blur still shows: the check reads something.
    let edge = at(&pixels, CELL + CLIP_SIDE - 1, SHAPE_ORIGIN as u32 + SHAPE_SIDE as u32 / 2);
    assert!(edge.1 > MARGIN_TOLERANCE, "the unclipped blur reaches the clip's edge: {edge:?}");
    println!("ok: the clipped path matches the whole one inside the clip, at most {worst} levels apart");
  });
}
