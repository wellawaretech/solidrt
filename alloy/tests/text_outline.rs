//! Validates a text's outline and blend mode on pixels
//! (okf/done/text-ignores-paint-props.md): where the outline lies and how
//! wide it is, that it never shows through a letter, that no background
//! shows between the two, and that a blend mode applies once wherever
//! letters, neighbours and an underline overlap.
//!
//! Every case paints one detached text over a solid background and reads
//! the frame back. Letters are red, outlines blue, backgrounds green, so a
//! channel says which of the three a pixel holds. Most use "l", whose
//! outline in Noto Sans is one upright rectangle: a row through it crosses
//! two straight vertical edges. "Inside a letter" is a pixel an opaque
//! render of the same text covers whole.
//!
//! Run: cargo test -p alloy --test text_outline

mod common;

use alloy::renderer::prelude::*;
use alloy::renderer::{BlendMode, Color, DisplayListBuilder, ISize, Point};
use alloy::rendertree::composite::paint_phase;
use alloy::rendertree::{
  BoundaryMode, Damage, ElementKind, FontPayload, Gradient, GradientStop, PlatformContext, Rectangle, RenderTree, Text,
  TextOutline, View, Window,
};
use std::borrow::Cow;

const W: u32 = 400;
const H: u32 = 300;
const ROOT: u64 = 1;
const BACK: u64 = 2;
const HOLDER: u64 = 3;
const TEXT: u64 = 4;
const LEAF: u64 = 5;
const NOTO_SANS: &[u8] = include_bytes!("../assets/fonts/NotoSans.ttf");

const RED: Color = Color::new_srgba(1.0, 0.0, 0.0, 1.0);
const GREEN: Color = Color::new_srgba(0.0, 1.0, 0.0, 1.0);
const BLUE: Color = Color::new_srgba(0.0, 0.0, 1.0, 1.0);
const CLEAR_RED: Color = Color::new_srgba(1.0, 0.0, 0.0, 0.0);
const HALF: f32 = 0.5;

const FONT_SIZE: f32 = 120.0;
const WIDTH: f32 = 6.0;
const X: f32 = 60.0;
const Y: f32 = 40.0;
// Above the largest cell a mask is made at (MAX_MASK_PPEM): stretched.
const LARGE_FONT: f32 = 300.0;

// 8-bit steps a channel may be off: each blend rounds once.
const TOLERANCE: i32 = 3;
// How far, in px, an outline's width summed off a row's coverage may be
// off: a straight edge's coverage is exact but for the 8-bit steps.
const WIDTH_TOLERANCE: f32 = 0.1;
// The same for a stretched cell, whose edges are sampled linearly.
const STRETCHED_TOLERANCE: f32 = 0.5;

// The refresh rate the headless (stepped) run reports; no check here reads
// the frame clock.
const FPS: u32 = 60;

type Pixel = [u8; 4];

fn with_alpha(color: Color, alpha: f32) -> Color {
  Color { alpha, ..color }
}

fn outline(color: Color, width: f32) -> Option<TextOutline> {
  Some(TextOutline { color, width })
}

fn text(content: &str, color: Color) -> Text {
  let mut text = Text::default();
  text.set_plain_text(content.to_string());
  text.set_font_size(Some(FONT_SIZE));
  text.set_x(Some(X));
  text.set_y(Some(Y));
  text.paint.set_color(Some(color));
  text
}

struct Bench<'a> {
  ctx: &'a alloy::Context,
  platform: PlatformContext,
}

impl Bench<'_> {
  // `text` over a solid `back`, in a holder painted by `mode`.
  fn draw(&self, name: &str, text: Text, back: Color, mode: BoundaryMode) -> Vec<u8> {
    let mut tree = RenderTree::new();
    tree.create_node(ROOT, Window::default().with_layout());
    tree.root = Some(ROOT);
    tree.create_node(BACK, Rectangle::default().no_layout());
    tree.create_node(HOLDER, View::default().no_layout());
    let content = text.computed_text.clone();
    tree.create_node(TEXT, text.no_layout());
    let mut leaf = alloy::rendertree::Span::default();
    leaf.set_text(content);
    tree.create_node(LEAF, leaf.no_layout());
    for (parent, child) in [(ROOT, BACK), (ROOT, HOLDER), (HOLDER, TEXT), (TEXT, LEAF)] {
      tree.insert_node(parent, child, None).expect("insert");
    }
    tree.edit(BACK, |el| match &mut el.kind {
      ElementKind::Rectangle(r) => {
        r.set_w(Some(W as f32));
        r.set_h(Some(H as f32));
        r.paint.set_color(Some(back))
      }
      _ => panic!("the background is a rect"),
    });
    tree.edit(HOLDER, |el| {
      el.repaint_boundary = mode;
      Damage::Paint
    });
    let mut builder = DisplayListBuilder::new(None);
    paint_phase(&mut builder, &mut tree, &self.platform, self.ctx);
    let list = builder.build().expect("frame display list");
    let frame = self.ctx.render_display_list_to_texture(&list, W, H, true).expect("frame rasterization");
    let pixels = self.ctx.read_texture(&frame, W, H).expect("texture readback");
    common::save_png(&format!("text_outline_{name}"), &pixels, W, H);
    pixels
  }

  fn on_green(&self, name: &str, text: Text) -> Vec<u8> {
    self.draw(name, text, GREEN, BoundaryMode::None)
  }
}

fn pixel(pixels: &[u8], x: u32, y: u32) -> Pixel {
  let i = ((y * W + x) * 4) as usize;
  pixels[i..i + 4].try_into().expect("four channels")
}

fn all(pixels: &[u8]) -> impl Iterator<Item = (u32, u32, Pixel)> + '_ {
  (0..H).flat_map(move |y| (0..W).map(move |x| (x, y, pixel(pixels, x, y))))
}

fn near(a: Pixel, b: Pixel) -> bool {
  a.iter().zip(b).all(|(a, b)| (*a as i32 - b as i32).abs() <= TOLERANCE)
}

// The pixels whole inside a letter of `text`, off an opaque red render of
// its own without the outline or the blend.
fn insides(bench: &Bench, name: &str, text: &Text) -> Vec<(u32, u32)> {
  let mut plain = text.clone();
  plain.set_outline(None);
  plain.paint.set_blend_mode(None);
  plain.paint.set_color(Some(RED));
  let pixels = bench.on_green(&format!("{name}_letters"), plain);
  let inside: Vec<(u32, u32)> =
    all(&pixels).filter(|(_, _, p)| *p == [255, 0, 0, 255]).map(|(x, y, _)| (x, y)).collect();
  assert!(!inside.is_empty(), "{name}: no letter drew");
  inside
}

fn expect_inside(bench: &Bench, name: &str, text: &Text, pixels: &[u8], want: Pixel) {
  for (x, y) in insides(bench, name, text) {
    let got = pixel(pixels, x, y);
    assert!(near(got, want), "{name}: inside a letter at ({x}, {y}) is {got:?}, want {want:?}");
  }
}

// The row through the middle of what drew: neither end of a stem.
fn middle_row(pixels: &[u8]) -> u32 {
  let rows: Vec<u32> = all(pixels).filter(|(_, _, p)| *p != [0, 255, 0, 255]).map(|(_, y, _)| y).collect();
  let (top, bottom) = (rows.iter().min().expect("ink"), rows.iter().max().expect("ink"));
  (top + bottom) / 2
}

// The blue on the middle row, in whole px.
fn blue_across(pixels: &[u8]) -> f32 {
  let y = middle_row(pixels);
  (0..W).map(|x| pixel(pixels, x, y)[2] as f32 / 255.0).sum()
}

fn main() {
  common::fail_on_panic();
  let platform = ore::platform::Platform::init(ore::platform::PlatformConfig { app_id: "solidrt", headless: true })
    .expect("Failed to initialize the platform");
  let app = alloy::setup(
    platform,
    "text outline",
    ISize::new(W as i64, H as i64),
    alloy::Mode::Stepped(alloy::SteppedConfig { fps: FPS }),
  );
  app.run(|ctx, _cmd_tx, _event_rx| {
    let platform =
      PlatformContext::new(vec![FontPayload { alias: Some("sans".to_string()), bytes: Cow::Borrowed(NOTO_SANS) }]);
    platform.set_window_size(W as f32, H as f32);
    platform.set_display_scale(1.0);
    let bench = Bench { ctx: &ctx, platform };
    the_band_is_as_wide_as_it_says(&bench);
    no_background_shows_at_the_letters_edge(&bench);
    a_hollow_text_shows_what_is_beneath(&bench);
    the_two_alphas_are_independent(&bench);
    a_gradient_fades_once(&bench);
    a_blend_applies_once(&bench);
    an_outlined_text_blends_as_one_picture(&bench);
    a_stretched_silhouette_keeps_its_width(&bench);
    a_snapshot_holds_the_same_picture(&bench);
    an_outline_alone_in_view_draws(&bench);
    println!("all text outline checks passed");
  });
}

fn the_band_is_as_wide_as_it_says(bench: &Bench) {
  let mut l = text("l", RED);
  l.set_outline(outline(BLUE, WIDTH));
  let pixels = bench.on_green("band", l.clone());
  let blue = blue_across(&pixels);
  assert!((blue - 2.0 * WIDTH).abs() <= WIDTH_TOLERANCE, "two bands of {WIDTH} hold {blue} px of blue");
  // All of it outside: the letter is the plain render's.
  expect_inside(bench, "band", &l, &pixels, [255, 0, 0, 255]);
  let mut plain = l.clone();
  plain.set_outline(None);
  let plain = bench.on_green("band_plain", plain);
  let red = |p: &[u8]| (0..W).map(|x| pixel(p, x, middle_row(p))[0] as f32 / 255.0).sum::<f32>();
  assert!((red(&pixels) - red(&plain)).abs() <= WIDTH_TOLERANCE, "the letter is as wide as without an outline");
  println!("ok: an outline of {WIDTH} is {:.2} px wide a side, outside the letter", blue / 2.0);
}

fn no_background_shows_at_the_letters_edge(bench: &Bench) {
  let mut l = text("l", RED);
  l.set_outline(outline(BLUE, WIDTH));
  let pixels = bench.on_green("edge", l);
  let y = middle_row(&pixels);
  let solid: Vec<u32> = (0..W).filter(|x| pixel(&pixels, *x, y)[2] >= 250).collect();
  let (first, last) = (solid[0], solid[solid.len() - 1]);
  assert!(last - first > 2 * WIDTH as u32, "the row crosses both bands");
  for x in first..=last {
    let p = pixel(&pixels, x, y);
    assert!(p[1] as i32 <= TOLERANCE, "background at ({x}, {y}), between the bands: {p:?}");
  }
  println!("ok: no background shows between a letter and its outline");
}

fn a_hollow_text_shows_what_is_beneath(bench: &Bench) {
  // Two stems so close that the outline of each reaches into the other.
  let mut two = text("ll", CLEAR_RED);
  two.set_letter_spacing(Some(-FONT_SIZE * 0.14));
  for (name, alpha) in [("hollow", 1.0), ("hollow_faded", HALF)] {
    two.set_outline(outline(with_alpha(BLUE, alpha), 2.0 * WIDTH));
    let pixels = bench.on_green(name, two.clone());
    expect_inside(bench, name, &two, &pixels, [0, 255, 0, 255]);
    // The outlines overlap, and an overlap is no denser.
    let level = (alpha * 255.0).round() as i32;
    let densest = all(&pixels).map(|(_, _, p)| p[2] as i32).max().expect("pixels");
    assert!((densest - level).abs() <= TOLERANCE, "{name}: the outline's densest pixel is {densest}, want {level}");
  }
  println!("ok: a hollow text shows what is beneath, a neighbour's outline too stays out");
}

fn the_two_alphas_are_independent(bench: &Bench) {
  let half = [128, 127, 0, 255];
  for (name, letter, line, inside) in [
    ("see_through_letter", HALF, 1.0, half),
    ("see_through_line", 1.0, HALF, [255, 0, 0, 255]),
    ("see_through_both", HALF, HALF, half),
  ] {
    let mut l = text("l", with_alpha(RED, letter));
    l.set_outline(outline(with_alpha(BLUE, line), WIDTH));
    let pixels = bench.on_green(name, l.clone());
    expect_inside(bench, name, &l, &pixels, inside);
    let blue = blue_across(&pixels);
    let want = 2.0 * WIDTH * line;
    assert!((blue - want).abs() <= WIDTH_TOLERANCE, "{name}: {blue} px of blue, want {want}");
  }
  println!("ok: the letters' alpha and the outline's do not touch each other");
}

fn a_gradient_fades_once(bench: &Bench) {
  // One color at one alpha all along: a gradient whose every pixel is known.
  let faded = || {
    let stop = |offset| GradientStop { offset, color: with_alpha(RED, HALF) };
    Gradient::linear_box(Point::zero(), Point::new(1.0, 0.0), vec![stop(0.0), stop(1.0)])
  };
  for (name, line) in [("gradient", None), ("gradient_outlined", outline(BLUE, WIDTH))] {
    let mut l = text("l", RED);
    l.paint.set_gradient(faded());
    l.set_outline(line);
    let pixels = bench.on_green(name, l.clone());
    expect_inside(bench, name, &l, &pixels, [128, 127, 0, 255]);
  }
  // A shape's gradient too.
  let mut paint = alloy::rendertree::PaintState::default();
  paint.set_gradient(faded());
  let rect = alloy::renderer::Rect::new(Point::zero(), alloy::renderer::Size::new(W as f32, H as f32));
  let mut builder = DisplayListBuilder::new(None);
  builder.draw_rect(&rect, &paint.to_paint_in(&rect));
  let list = builder.build().expect("a list");
  let frame = bench.ctx.render_display_list_to_texture(&list, W, H, true).expect("rasterization");
  let pixels = bench.ctx.read_texture(&frame, W, H).expect("readback");
  let got = pixel(&pixels, W / 2, H / 2);
  assert!(near(got, [128, 0, 0, 128]), "a rect's gradient at half alpha is {got:?}, premultiplied");
  println!("ok: a gradient's own alpha fades it once, on a text and on a rect");
}

// Letters with descenders over an underline drawn through them.
fn underlined(color: Color) -> Text {
  let mut text = text("gjpq", color);
  text.set_underline(Some(true));
  text.set_underline_offset(Some(FONT_SIZE * 0.08));
  text.set_underline_thickness(Some(FONT_SIZE * 0.1));
  text
}

fn a_blend_applies_once(bench: &Bench) {
  let gray = |v: f32| Color::new_srgba(v, v, v, 1.0);
  let mut text = underlined(gray(HALF));
  text.paint.set_blend_mode(Some(BlendMode::Multiply));
  let pixels = bench.draw("multiply", text.clone(), gray(0.8), BoundaryMode::None);
  let once = (HALF * 0.8 * 255.0).round() as i32;
  let darkest = all(&pixels).map(|(_, _, p)| p[0] as i32).min().expect("pixels");
  assert!((darkest - once).abs() <= TOLERANCE, "the darkest pixel is {darkest}, one multiply gives {once}");
  // It blends at all: `plus` brightens where source-over would paint.
  text.paint.set_blend_mode(Some(BlendMode::Plus));
  let pixels = bench.draw("plus", text, gray(0.25), BoundaryMode::None);
  let once = (0.75 * 255.0f32).round() as i32;
  let brightest = all(&pixels).map(|(_, _, p)| p[0] as i32).max().expect("pixels");
  assert!((brightest - once).abs() <= TOLERANCE, "the brightest pixel is {brightest}, one plus gives {once}");
  println!("ok: a blend mode applies once where a descender crosses the underline");
}

fn an_outlined_text_blends_as_one_picture(bench: &Bench) {
  // Red letters and a blue line, screened onto green: each adds its own
  // channel to the green, and the blue under a letter stays hidden.
  let mut text = underlined(RED);
  text.set_outline(outline(BLUE, WIDTH));
  text.paint.set_blend_mode(Some(BlendMode::Screen));
  let pixels = bench.on_green("screen", text.clone());
  expect_inside(bench, "screen", &text, &pixels, [255, 255, 0, 255]);
  assert!(all(&pixels).any(|(_, _, p)| near(p, [0, 255, 255, 255])), "the outline is screened too");
  println!("ok: an outlined text blends as one picture");
}

fn a_stretched_silhouette_keeps_its_width(bench: &Bench) {
  let mut l = text("l", RED);
  l.set_font_size(Some(LARGE_FONT));
  l.set_y(Some(-Y));
  let width = 4.0 * WIDTH;
  l.set_outline(outline(BLUE, width));
  let pixels = bench.on_green("stretched", l.clone());
  let blue = blue_across(&pixels);
  assert!((blue - 2.0 * width).abs() <= STRETCHED_TOLERANCE, "two bands of {width} hold {blue} px of blue");
  expect_inside(bench, "stretched", &l, &pixels, [255, 0, 0, 255]);
  println!("ok: above the largest cell the outline is {:.2} px for {width}", blue / 2.0);
}

fn a_snapshot_holds_the_same_picture(bench: &Bench) {
  let mut text = underlined(with_alpha(RED, HALF));
  text.set_outline(outline(with_alpha(BLUE, HALF), WIDTH));
  let direct = bench.on_green("direct", text.clone());
  let snapshot = bench.draw("snapshot", text, GREEN, BoundaryMode::Snapshot);
  for ((x, y, a), (_, _, b)) in all(&direct).zip(all(&snapshot)) {
    assert!(near(a, b), "({x}, {y}) is {a:?} drawn directly and {b:?} off a snapshot");
  }
  println!("ok: an outlined text in a snapshot boundary draws the same");
}

fn an_outline_alone_in_view_draws(bench: &Bench) {
  // A small letter above the window by more than the line height of slack a
  // text's extent has anyway, under an outline that reaches back in.
  const SMALL_FONT: f32 = 10.0;
  const WIDE: f32 = 40.0;
  let mut l = text("l", RED);
  l.set_font_size(Some(SMALL_FONT));
  l.set_y(Some(-WIDE * 0.8));
  l.set_outline(outline(BLUE, WIDE));
  let pixels = bench.on_green("culled", l);
  assert!(all(&pixels).any(|(_, _, p)| p == [0, 0, 255, 255]), "the outline in view was culled with its letter");
  println!("ok: an outline draws where only it is in view");
}
