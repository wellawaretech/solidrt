//! Validates the glyph run op (okf/done/own-renderer.md, stage 2, text
//! straight into the frame): a word's mask cells from the engine's
//! rasterizer packed into an atlas texture, recorded as `draw_glyphs` into
//! a display list, drawn by anvil's glyph program into an offscreen frame,
//! read back and compared pixel for pixel with the same cells composited on
//! the CPU - which checks the orientation, the atlas mapping and the
//! premultiplied blend at once. Then a half-transparent red run over it,
//! every coverage mode against the same cells remapped on the CPU, for a
//! light word and a dark one, and a gradient run whose color follows the
//! ramp across the word.
//!
//! Run: cargo test -p alloy --test glyph_run

mod common;

use alloy::renderer::prelude::*;
use alloy::renderer::{BlendMode, DisplayListBuilder, ISize, Texture, TileMode};
use alloy::rendertree::text::glyphs::{
  AtlasPacker, CellKind, CellRequest, Fallback, FontSet, GlyphAtlas, Hint, Rasterizer, ShapeStyle, ShapedGlyphs,
};
use alloy::rendertree::FontPayload;
use alloy::{CoverageMode, CoveragePolicy, GlyphQuad, GlyphRun, GradientKind, RampGradient, SamplerState, RAMP_WIDTH};
use std::borrow::Cow;
use std::sync::Arc;

const NOTO_SANS: &[u8] = include_bytes!("../assets/fonts/NotoSans.ttf");
const SIZE: f32 = 32.0;
const WEIGHT: u16 = 500;
const WORD: &str = "Hello";
const FRAME_W: u32 = 192;
const FRAME_H: u32 = 48;
const PEN_X: f32 = 8.0;
const BASELINE_Y: f32 = 36.0;
// Where the second, red run starts: over the first word's tail.
const RED_PEN_X: f32 = 48.0;
// The GPU blends in 8 bits per quad while the CPU composite stays in
// floats, so overlapping runs may differ by a rounding step or two.
const TOLERANCE: i32 = 3;
// The sRGB-ish gamma the remap modes were tuned around.
const REMAP_GAMMA: f32 = 2.2;
// The frame is drawn multisampled, as a window frame is.
const AA: bool = true;
// A pixel counts as inked for the gradient read when its alpha is at least
// this (the solid interior of a stem, not an edge).
const INK_MIN: u8 = 200;
const WHITE: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
const HALF_RED: [f32; 4] = [1.0, 0.0, 0.0, 0.5];
// A dark, opaque text color: below LIGHT_TEXT_LUMA, so the polarity-aware
// modes take their dark branch.
const DARK: [f32; 4] = [0.1, 0.1, 0.2, 1.0];

fn word_quads(shaped: &ShapedGlyphs, atlas: &GlyphAtlas<u16>, pen_x: f32, baseline: f32) -> Vec<GlyphQuad> {
  let mut quads = Vec::new();
  for g in &shaped.glyphs {
    let Some(p) = atlas.packer().placement(g.id) else { continue };
    if p.width == 0 {
      continue;
    }
    let x = (pen_x + g.x).floor() + p.left as f32;
    let y = (baseline + g.y).round() - p.top as f32;
    quads.push(GlyphQuad {
      dst: [x, y, p.width as f32, p.height as f32],
      src: [p.x as f32, p.y as f32, p.width as f32, p.height as f32],
    });
  }
  quads
}

// Rec. 709 luminance weights and the lightness past which text is light
// to the polarity-aware modes; DirectWrite's lightness and intensity
// weights and its contrast fade (anvil's glyph program, exec.rs
// GLYPH_FRAGMENT, holds the same constants).
const LUMA: [f32; 3] = [0.2126, 0.7152, 0.0722];
const LIGHT_TEXT_LUMA: f32 = 0.5;
const DWRITE_LIGHTNESS: [f32; 3] = [0.30, 0.59, 0.11];
const DWRITE_FADE_SLOPE: f32 = 4.0;
const DWRITE_FADE_END: f32 = 3.0;
const DWRITE_INTENSITY: [f32; 3] = [0.25, 0.5, 0.25];

fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
  a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

// A coverage byte's value under `policy` for text of `color`, as
// `CoverageMode` defines each mode: the CPU reference the GPU's glyph
// program is checked against.
fn remap(c: f32, color: [f32; 4], policy: CoveragePolicy) -> f32 {
  let rgb = [color[0], color[1], color[2]];
  let light = dot3(rgb, LUMA) > LIGHT_TEXT_LUMA;
  let g = policy.gamma;
  match policy.mode {
    CoverageMode::Naive => c,
    CoverageMode::LinearLight => {
      if light {
        c.powf(1.0 / g)
      } else {
        1.0 - (1.0 - c).powf(1.0 / g)
      }
    }
    CoverageMode::PolarityRemap => {
      if light {
        (1.0 - (1.0 - c).powf(g)).powf(1.0 / g)
      } else {
        c
      }
    }
    CoverageMode::PolarityLinear => {
      if light {
        c.powf(1.0 / g)
      } else {
        c
      }
    }
    CoverageMode::DirectWrite => {
      let k = policy.contrast * (dot3(rgb, DWRITE_LIGHTNESS) * -DWRITE_FADE_SLOPE + DWRITE_FADE_END).clamp(0.0, 1.0);
      let f = dot3(rgb, DWRITE_INTENSITY);
      let r = policy.gamma_ratios();
      let c = c * (k + 1.0) / (c * k + 1.0);
      c + c * (1.0 - c) * ((r[0] * f + r[1]) * c + (r[2] * f + r[3]))
    }
  }
}

// The runs' quads composited on the CPU in their runs' colors, their
// coverage under `policy`: premultiplied source-over in floats.
fn composite(runs: &[Run], packer: &AtlasPacker<u16>, policy: CoveragePolicy) -> Vec<f32> {
  let (atlas_w, _) = packer.size();
  let texels = packer.texels();
  let mut out = vec![0f32; (FRAME_W * FRAME_H) as usize * 4];
  for (q, color) in runs.iter().flat_map(|run| run.quads.iter().map(move |q| (q, run.color))) {
    let (dx, dy, w, h) = (q.dst[0] as i32, q.dst[1] as i32, q.dst[2] as u32, q.dst[3] as u32);
    let (sx, sy) = (q.src[0] as u32, q.src[1] as u32);
    for j in 0..h {
      for i in 0..w {
        let (x, y) = (dx + i as i32, dy + j as i32);
        if x < 0 || y < 0 || x >= FRAME_W as i32 || y >= FRAME_H as i32 {
          continue;
        }
        // A mask atlas holds one coverage byte per texel.
        let texel = ((sy + j) * atlas_w + sx + i) as usize;
        let coverage = remap(texels[texel] as f32 / 255.0, color, policy);
        let a = coverage * color[3];
        let src = [color[0] * a, color[1] * a, color[2] * a, a];
        let px = (y as u32 * FRAME_W + x as u32) as usize * 4;
        for k in 0..4 {
          out[px + k] = src[k] + out[px + k] * (1.0 - a);
        }
      }
    }
  }
  out
}

// The first pixel channel further than TOLERANCE from `expected`, as a
// message; None when every channel is within it.
fn mismatch(pixels: &[u8], expected: impl Iterator<Item = i32>) -> Option<String> {
  for (i, (&got, want)) in pixels.iter().zip(expected).enumerate() {
    if (got as i32 - want).abs() > TOLERANCE {
      let px = i as u32 / 4;
      return Some(format!("pixel ({}, {}) channel {}: got {got}, expected {want}", px % FRAME_W, px / FRAME_W, i % 4));
    }
  }
  None
}

fn alpha_sum(pixels: &[u8]) -> u64 {
  pixels.chunks(4).map(|p| p[3] as u64).sum()
}

/// The checks run so far and the ones that failed.
#[derive(Default)]
struct Report {
  failed: Vec<String>,
}

impl Report {
  fn check(&mut self, what: &str, failure: Option<String>) {
    match failure {
      None => println!("ok: {what}"),
      Some(why) => {
        println!("FAIL: {what}: {why}");
        self.failed.push(what.to_string());
      }
    }
  }
}

// `runs` recorded as one draw_glyphs each into a frame, drawn offscreen
// and read back, rows top first.
fn draw_runs(ctx: &alloy::Context, atlas: &Texture, runs: &[Run], policy: CoveragePolicy) -> Vec<u8> {
  let mut b = DisplayListBuilder::new(None);
  for run in runs {
    // The contract takes the run shared, as a text keeps it.
    let quads = GlyphRun::new(run.quads.clone());
    let gradient = run.gradient.clone().map(Arc::new);
    b.draw_glyphs(atlas, &quads, run.color, policy, gradient.as_ref(), BlendMode::SourceOver);
  }
  let dl = b.build().expect("a builder always builds a list");
  let frame = ctx.render_display_list_to_texture(&dl, FRAME_W, FRAME_H, AA).expect("frame rasterization");
  ctx.read_texture(&frame, FRAME_W, FRAME_H).expect("frame readback")
}

// One run's quads, its color and the gradient it takes its color from:
// what a `<text>` records per paint.
struct Run {
  quads: Vec<GlyphQuad>,
  color: [f32; 4],
  gradient: Option<RampGradient>,
}

fn solid(quads: Vec<GlyphQuad>, color: [f32; 4]) -> Run {
  Run { quads, color, gradient: None }
}

// The refresh rate the headless (stepped) run reports; no check here reads
// the frame clock.
const FPS: u32 = 60;

fn main() {
  common::fail_on_panic();
  let platform = ore::platform::Platform::init(ore::platform::PlatformConfig { app_id: "solidrt", headless: true })
    .expect("Failed to initialize the platform");
  let app =
    alloy::setup(platform, "glyph run", ISize::new(640, 240), alloy::Mode::Stepped(alloy::SteppedConfig { fps: FPS }));
  app.run(|ctx, _cmd_tx, _event_rx| {
    let fonts = FontSet::from_payloads(
      &[FontPayload { alias: Some("sans".to_string()), bytes: Cow::Borrowed(NOTO_SANS) }],
      |alias, e| panic!("{alias}: {e}"),
    );
    let face = fonts.face(0).expect("the shipped face");
    let style =
      ShapeStyle { weight: WEIGHT, stretch: 100.0, italic: false, size: SIZE, line_height: 0.0, letter_spacing: 0.0 };
    let shaped = ShapedGlyphs::shape(&fonts, 0, WORD, &style, Fallback::Faces(&[])).expect("shaped");
    let request = CellRequest {
      kind: CellKind::Mask { ppem: SIZE },
      weight: face.weight_setting(WEIGHT),
      width: None,
      italic: None,
      synthetic_bold: face.synthetic_bold(WEIGHT),
      synthetic_italic: false,
      phase: 0.0,
      darken: 0.0,
      hint: Hint::Off,
      outline: 0.0,
      glyphs: shaped.glyphs.iter().map(|g| g.id).collect(),
    };
    let cells = Rasterizer::default().rasterize(face.bytes(), face.styles(), &request).expect("a font");
    let mut atlas = GlyphAtlas::new(
      &ctx,
      AtlasPacker::new(CellKind::Mask { ppem: SIZE }, 2048),
      SamplerState::default(),
      "glyph-run-example",
    )
    .expect("atlas texture");
    for cell in cells {
      atlas.insert(cell);
    }
    atlas.flush(&ctx).expect("atlas upload");
    // The handle a recording draws the atlas through, read after the flush.
    let handle = ctx
      .textures
      .get(atlas.texture())
      .and_then(|entry| entry.handle.clone())
      .expect("the atlas has a renderer handle");
    let mut report = Report::default();

    // A white word under naive coverage: every pixel against the CPU
    // composite.
    let white = word_quads(&shaped, &atlas, PEN_X, BASELINE_Y);
    assert!(!white.is_empty(), "the word has glyph quads");
    let naive = CoveragePolicy { mode: CoverageMode::Naive, gamma: REMAP_GAMMA, ..CoveragePolicy::default() };
    let white_pixels = draw_runs(&ctx, &handle, &[solid(white.clone(), WHITE)], naive);
    report.check("the white word has ink", (alpha_sum(&white_pixels) == 0).then(|| "no ink".to_string()));
    let expected = composite(&[solid(white.clone(), WHITE)], atlas.packer(), naive);
    report.check(
      "white word, naive, matches the CPU composite",
      mismatch(&white_pixels, expected.iter().map(|v| (v * 255.0).round() as i32)),
    );

    // A half-transparent red run over its tail, as a second op: the two
    // blend source-over.
    let red = word_quads(&shaped, &atlas, RED_PEN_X, BASELINE_Y);
    let both = [solid(white.clone(), WHITE), solid(red, HALF_RED)];
    let both_pixels = draw_runs(&ctx, &handle, &both, naive);
    let expected = composite(&both, atlas.packer(), naive);
    report.check(
      "white and half red, naive, matches the CPU composite",
      mismatch(&both_pixels, expected.iter().map(|v| (v * 255.0).round() as i32)),
    );

    // Every other coverage mode, for a light word and a dark one (the
    // polarity-aware modes branch on the text's lightness), each against the
    // CPU remap; the remap modes at the gamma they were tuned around, the
    // DirectWrite mode at its default policy.
    let modes = [
      (
        "linear light",
        CoveragePolicy { mode: CoverageMode::LinearLight, gamma: REMAP_GAMMA, ..CoveragePolicy::default() },
      ),
      (
        "polarity remap",
        CoveragePolicy { mode: CoverageMode::PolarityRemap, gamma: REMAP_GAMMA, ..CoveragePolicy::default() },
      ),
      (
        "polarity linear",
        CoveragePolicy { mode: CoverageMode::PolarityLinear, gamma: REMAP_GAMMA, ..CoveragePolicy::default() },
      ),
      ("DirectWrite", CoveragePolicy::default()),
    ];
    for (name, policy) in modes {
      for (polarity, color) in [("light", WHITE), ("dark", DARK)] {
        let runs = [solid(white.clone(), color)];
        let pixels = draw_runs(&ctx, &handle, &runs, policy);
        let expected = composite(&runs, atlas.packer(), policy);
        report.check(
          &format!("{polarity} word, {name}, matches the CPU remap"),
          mismatch(&pixels, expected.iter().map(|v| (v * 255.0).round() as i32)),
        );
      }
    }

    // A gradient run: red at the word's pen to blue at its advance, so its
    // first stem reads red and its last reads blue, and the coverage still
    // shapes the glyphs (the same alpha as the white word).
    let ramp: Vec<[u8; 4]> = (0..RAMP_WIDTH)
      .map(|i| {
        let t = i as f32 / (RAMP_WIDTH - 1) as f32;
        [((1.0 - t) * 255.0).round() as u8, 0, (t * 255.0).round() as u8, 255]
      })
      .collect();
    let advance = shaped.metrics.advance;
    let gradient = RampGradient {
      kind: GradientKind::Linear,
      x_row: [1.0 / advance, 0.0, -PEN_X / advance],
      y_row: [0.0; 3],
      tile: TileMode::Clamp,
      ramp,
    };
    let graded = Run { quads: white.clone(), color: WHITE, gradient: Some(gradient) };
    let graded_pixels = draw_runs(&ctx, &handle, std::slice::from_ref(&graded), naive);
    let alphas = |pixels: &[u8]| pixels.chunks(4).map(|p| p[3]).collect::<Vec<u8>>();
    report.check(
      "the gradient changes color, not coverage",
      (alphas(&graded_pixels) != alphas(&white_pixels)).then(|| "the alphas differ".to_string()),
    );
    let inked =
      |x: u32| (0..FRAME_H).map(|y| ((y * FRAME_W + x) as usize) * 4).find(|&i| graded_pixels[i + 3] >= INK_MIN);
    let left = (0..FRAME_W).find_map(inked).expect("an inked column on the left");
    let right = (0..FRAME_W).rev().find_map(inked).expect("an inked column on the right");
    let (l, r) = (&graded_pixels[left..left + 3], &graded_pixels[right..right + 3]);
    report.check(
      "a gradient run reads red to blue across the word",
      (l[0] <= l[2] || r[2] <= r[0]).then(|| format!("first stem {l:?}, last stem {r:?}")),
    );

    atlas.destroy(&ctx);
    assert!(report.failed.is_empty(), "glyph run example: {} checks failed", report.failed.len());
    println!("glyph run example: all checks passed");
  });
}
