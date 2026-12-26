// The glyph engine (rendertree/text/glyphs): the font set, the caret path
// over the cluster map, mask and distance-field cells, the atlas packer
// and the text atlas. The layout contract itself is pinned by
// text_baseline.rs.
use crate::gpu::{CoverageMode, CoveragePolicy, TextureFormat};
use crate::rendertree::text::glyphs::{
  split_phase, stretch_rank, text_cell_request, weight_rank, AtlasPacker, Cell, CellJob, CellKind, CellRequest,
  CellState, CellWorker, CellsDone, Dirty, FaceId, FaceQuery, FallbackChain, FontBytes, FontHandle, FontSet, GlyphKey,
  Hint, InsertOutcome, JobPriority, Rasterizer, ShapeStyle, ShapedGlyphs, Side, StyleKey, TextAtlas, TextRendering,
  WarmRequest, MSDF_BYTES_PER_TEXEL, PHASES,
};
use crate::rendertree::text::{prepare_units, Fallback, RunStyle};
use crate::rendertree::text::{FontStyle, FontWeight};
use crate::rendertree::{FontPayload, PaintState, PlatformContext};
use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const NOTO_SANS: &[u8] = include_bytes!("../../assets/fonts/NotoSans.ttf");
const NOTO_SANS_MONO: &[u8] = include_bytes!("../../assets/fonts/NotoSansMono.ttf");
const NOTO_SERIF: &[u8] = include_bytes!("../../assets/fonts/NotoSerif.ttf");
// A code point no font has: the last private-use character.
const UNCOVERED: char = '\u{10FFFD}';

// The size every shaping check shapes at.
const SIZE: f32 = 16.0;

fn noto() -> FontPayload {
  FontPayload { alias: Some("sans".to_string()), bytes: Cow::Borrowed(NOTO_SANS) }
}

// The shared bytes a rasterizer reads Noto Sans from.
fn noto_bytes() -> FontBytes {
  Arc::new(NOTO_SANS)
}

fn mono() -> FontPayload {
  FontPayload { alias: Some("mono".to_string()), bytes: Cow::Borrowed(NOTO_SANS_MONO) }
}

fn serif() -> FontPayload {
  FontPayload { alias: Some("serif".to_string()), bytes: Cow::Borrowed(NOTO_SERIF) }
}

fn fonts(payloads: &[FontPayload]) -> FontSet {
  FontSet::from_payloads(payloads, |alias, e| panic!("{alias}: {e}"))
}

// A regular, normal-width style at `size` with `letter_spacing`.
fn shaping(size: f32, letter_spacing: f32) -> ShapeStyle {
  ShapeStyle { weight: 400, stretch: 100.0, italic: false, size, line_height: 0.0, letter_spacing }
}

fn shape_one(fonts: &FontSet, text: &str, size: f32) -> ShapedGlyphs {
  ShapedGlyphs::shape(fonts, 0, text, &shaping(size, 0.0), Fallback::Faces(&[])).expect("shaped")
}

fn style(weight: FontWeight) -> RunStyle {
  RunStyle {
    font_family: "sans".to_string(),
    font_size: SIZE,
    font_style: FontStyle::Normal,
    font_weight: weight,
    font_stretch: 100.0,
    line_height: 0.0,
    letter_spacing: 0.0,
    paint: PaintState::default(),
  }
}

#[test]
fn font_set_resolves_alias_family_and_fallback() {
  let fonts = fonts(&[noto()]);
  assert_eq!(fonts.resolve("sans", &FaceQuery::REGULAR), Some(0));
  assert_eq!(fonts.resolve("Noto Sans", &FaceQuery::REGULAR), Some(0));
  // An unknown family falls back to the sans role.
  assert_eq!(fonts.resolve("No Such Font", &FaceQuery::REGULAR), Some(0));
  assert!(FontSet::default().resolve("sans", &FaceQuery::REGULAR).is_none());
}

#[test]
fn shipped_noto_is_variable_in_weight() {
  let fonts = fonts(&[noto()]);
  let face = fonts.face(0).expect("face registered");
  assert_eq!(face.weight_setting(700), Some(700.0));
  assert!(!face.synthetic_bold(700), "a weight axis replaces synthetic bold");
  // Bold advances differ from regular ones on a variable font.
  let regular = shape_one(&fonts, "Hamburg", SIZE);
  let bold =
    ShapedGlyphs::shape(&fonts, 0, "Hamburg", &ShapeStyle { weight: 700, ..shaping(SIZE, 0.0) }, Fallback::Faces(&[]))
      .expect("shaped");
  assert!(bold.metrics.advance > regular.metrics.advance);
}

// Where the sfnt table directory's records start, and the size of one.
const TABLE_RECORDS: usize = 12;
const TABLE_RECORD_SIZE: usize = 16;
// The record's offset field, after the tag and the checksum.
const RECORD_OFFSET: usize = 8;
// OS/2's usWeightClass, usWidthClass and fsSelection fields, and
// fsSelection's italic bit.
const OS2_WEIGHT_CLASS: usize = 4;
const OS2_WIDTH_CLASS: usize = 6;
const OS2_FS_SELECTION: usize = 62;
// fsSelection's slant bits: italic, oblique, and neither.
const FS_SELECTION_ITALIC: u16 = 1;
const FS_SELECTION_OBLIQUE: u16 = 1 << 9;
const UPRIGHT: u16 = 0;
// What the `fvar` tag becomes: no axis tag, and still sorted where `fvar`
// was, so the directory stays ordered.
const HIDDEN_FVAR: &[u8; 4] = b"fvaq";

// usWidthClass values: condensed (75%) and normal (100%).
const WIDTH_CONDENSED: u16 = 3;
const WIDTH_NORMAL: u16 = 5;

// Noto Sans made static, as a file shipped at one weight is: its `fvar`
// renamed so neither parser sees an axis, its OS/2 weight class set to
// `weight` and its italic bit to `italic`, at normal width, under the
// alias "display".
fn static_noto(weight: u16, italic: bool) -> FontPayload {
  static_noto_at(weight, if italic { FS_SELECTION_ITALIC } else { UPRIGHT }, WIDTH_NORMAL)
}

// `static_noto` with the fsSelection slant bits `slant` and the OS/2 width
// class `width`.
fn static_noto_at(weight: u16, slant: u16, width: u16) -> FontPayload {
  let mut bytes = NOTO_SANS.to_vec();
  let tables = u16::from_be_bytes([bytes[4], bytes[5]]) as usize;
  let mut os2 = None;
  for i in 0..tables {
    let record = TABLE_RECORDS + i * TABLE_RECORD_SIZE;
    let field = record + RECORD_OFFSET;
    match &bytes[record..record + 4] {
      b"fvar" => bytes[record..record + 4].copy_from_slice(HIDDEN_FVAR),
      b"OS/2" => os2 = Some(u32::from_be_bytes(bytes[field..field + 4].try_into().expect("four bytes")) as usize),
      _ => {}
    }
  }
  let os2 = os2.expect("Noto Sans has an OS/2 table");
  bytes[os2 + OS2_WEIGHT_CLASS..os2 + OS2_WEIGHT_CLASS + 2].copy_from_slice(&weight.to_be_bytes());
  bytes[os2 + OS2_WIDTH_CLASS..os2 + OS2_WIDTH_CLASS + 2].copy_from_slice(&width.to_be_bytes());
  let selection = os2 + OS2_FS_SELECTION;
  let flags = u16::from_be_bytes([bytes[selection], bytes[selection + 1]]);
  let flags = (flags & !(FS_SELECTION_ITALIC | FS_SELECTION_OBLIQUE)) | slant;
  bytes[selection..selection + 2].copy_from_slice(&flags.to_be_bytes());
  FontPayload { alias: Some("display".to_string()), bytes: Cow::Owned(bytes) }
}

#[test]
fn static_faces_synthesize_only_what_they_lack() {
  let regular = fonts(&[static_noto(400, false)]);
  let regular = regular.face(0).expect("face registered");
  assert_eq!(regular.weight_setting(700), None, "the static face has no weight axis");
  assert!(regular.synthetic_bold(700), "a static regular face is emboldened at 700");
  assert!(!regular.synthetic_bold(400));
  assert!(regular.synthetic_italic(), "an upright face is slanted for italic");

  let bold = fonts(&[static_noto(700, false)]);
  let bold = bold.face(0).expect("face registered");
  assert!(!bold.synthetic_bold(700), "a static bold face at 700 draws as the file does");

  let italic = fonts(&[static_noto(400, true)]);
  let italic = italic.face(0).expect("face registered");
  assert!(!italic.synthetic_italic(), "an italic face is not slanted a second time");
}

// A request at `weight`, upright and at normal width.
fn at(weight: u16) -> FaceQuery {
  FaceQuery { weight, ..FaceQuery::REGULAR }
}

#[test]
fn a_static_family_picks_its_face_by_weight() {
  let fonts = fonts(&[static_noto(400, false), static_noto(700, false)]);
  let (regular, bold) = (Some(0), Some(1));
  assert_eq!(fonts.resolve_exact("display", &at(400)), regular);
  assert_eq!(fonts.resolve_exact("display", &at(700)), bold, "fontWeight 700 draws the bold file");
  assert_eq!(fonts.resolve_exact("display", &at(600)), bold, "above medium looks heavier first");
  assert_eq!(fonts.resolve_exact("display", &at(900)), bold);
  assert_eq!(fonts.resolve_exact("display", &at(500)), regular, "medium looks lighter before past medium");
  assert_eq!(fonts.resolve_exact("display", &at(300)), regular, "nothing lighter: the next heavier");
  assert_eq!(fonts.resolve_exact("Noto Sans", &at(700)), bold, "the family name holds both files too");
  let face = fonts.face(1).expect("bold face");
  assert!(!face.synthetic_bold(700), "the matched bold file is not emboldened");

  // From normal to medium, a heavier face up to medium comes first, a
  // face past medium after a lighter one.
  let fonts = self::fonts(&[static_noto(300, false), static_noto(500, false)]);
  assert_eq!(fonts.resolve_exact("display", &at(400)), Some(1));
  let fonts = self::fonts(&[static_noto(300, false), static_noto(600, false)]);
  assert_eq!(fonts.resolve_exact("display", &at(400)), Some(0));
  assert_eq!(fonts.resolve_exact("display", &at(700)), Some(1));

  // A variable face whose range holds the weight beats a static one beside
  // it; on a tie, the first registered wins.
  let fonts = self::fonts(&[static_noto(400, false), noto()]);
  assert_eq!(fonts.resolve_exact("Noto Sans", &at(700)), Some(1));
  assert_eq!(fonts.resolve_exact("Noto Sans", &at(400)), Some(0));
}

#[test]
fn css_ranks_ranges_in_search_order() {
  // Inside a variable range, at no distance.
  assert_eq!(weight_rank((100.0, 900.0), 700), (Side::Inside, 0));
  // From normal to medium: heavier up to medium, then lighter, then past
  // medium, by where the range starts.
  assert_eq!(weight_rank((480.0, 480.0), 450).0, Side::Near);
  assert_eq!(weight_rank((450.0, 800.0), 400).0, Side::Near, "a range starting up to medium");
  assert_eq!(weight_rank((300.0, 300.0), 450).0, Side::Far);
  assert_eq!(weight_rank((550.0, 900.0), 400).0, Side::PastMedium);
  // Below normal looks lighter first, above medium heavier first.
  assert_eq!(weight_rank((200.0, 200.0), 300).0, Side::Near);
  assert_eq!(weight_rank((400.0, 400.0), 300).0, Side::Far);
  assert_eq!(weight_rank((800.0, 800.0), 700).0, Side::Near);
  assert_eq!(weight_rank((600.0, 600.0), 700).0, Side::Far);
  // On one side, the nearer edge first.
  assert!(weight_rank((600.0, 600.0), 700) < weight_rank((500.0, 500.0), 700));
  assert!(weight_rank((300.0, 600.0), 700) < weight_rank((400.0, 500.0), 700));
  // Width: at or below normal looks narrower first, above it wider first.
  assert_eq!(stretch_rank((75.0, 75.0), 100.0).0, Side::Near);
  assert_eq!(stretch_rank((125.0, 125.0), 100.0).0, Side::Far);
  assert_eq!(stretch_rank((125.0, 125.0), 110.0).0, Side::Near);
  assert_eq!(stretch_rank((62.5, 100.0), 110.0).0, Side::Far);
}

#[test]
fn a_static_family_matches_style_before_weight() {
  let fonts = fonts(&[static_noto(400, false), static_noto(400, true), static_noto(700, false)]);
  let italic = |weight| FaceQuery { italic: true, ..at(weight) };
  assert_eq!(fonts.resolve_exact("display", &italic(400)), Some(1));
  assert_eq!(fonts.resolve_exact("display", &italic(700)), Some(1), "the italic file, emboldened");
  assert!(fonts.face(1).expect("italic face").synthetic_bold(700));
  assert_eq!(fonts.resolve_exact("display", &at(700)), Some(2));

  // No italic file: the weight's upright face, slanted.
  let fonts = self::fonts(&[static_noto(400, false), static_noto(700, false)]);
  assert_eq!(fonts.resolve_exact("display", &italic(700)), Some(1));
  assert!(fonts.face(1).expect("bold face").synthetic_italic());

  // Oblique sits between: after italic for an italic request, before
  // italic for an upright one, and before upright for an italic one.
  let oblique = static_noto_at(400, FS_SELECTION_OBLIQUE, WIDTH_NORMAL);
  let fonts = self::fonts(&[static_noto(400, false), oblique.clone(), static_noto(400, true)]);
  assert_eq!(fonts.resolve_exact("display", &italic(400)), Some(2));
  let fonts = self::fonts(&[static_noto(400, false), oblique.clone()]);
  assert_eq!(fonts.resolve_exact("display", &italic(400)), Some(1));
  let fonts = self::fonts(&[static_noto(400, true), oblique]);
  assert_eq!(fonts.resolve_exact("display", &at(400)), Some(1));
  assert!(!fonts.face(1).expect("oblique face").synthetic_italic(), "an oblique face is slanted already");
}

#[test]
fn a_static_family_matches_stretch_first() {
  let fonts = fonts(&[static_noto_at(400, UPRIGHT, WIDTH_CONDENSED), static_noto_at(700, UPRIGHT, WIDTH_NORMAL)]);
  let (condensed, normal) = (Some(0), Some(1));
  assert_eq!(fonts.resolve_exact("display", &FaceQuery::REGULAR), normal, "the width decides before the weight");
  let width = |stretch| FaceQuery { stretch, ..FaceQuery::REGULAR };
  assert_eq!(fonts.resolve_exact("display", &width(75.0)), condensed);
  assert_eq!(fonts.resolve_exact("display", &width(87.5)), condensed, "at or below normal looks narrower first");
  assert_eq!(fonts.resolve_exact("display", &width(110.0)), normal, "nothing wider: the next narrower");
}

#[test]
fn fallback_tries_a_familys_best_match_first() {
  let fonts = fonts(&[noto(), static_noto(400, false), static_noto(700, false)]);
  assert_eq!(fonts.fallback_chain(0, &FaceQuery::REGULAR), vec![1, 2]);
  assert_eq!(fonts.fallback_chain(0, &at(700)), vec![2, 1]);
  assert_eq!(fonts.fallback_chain(2, &at(700)), vec![0, 1], "the primary is skipped, its family stays");

  // A face without an alias is a group of its family name, after the
  // aliased groups, and does not join an aliased group of that family.
  let unaliased = FontPayload { alias: None, ..static_noto(700, false) };
  let fonts = self::fonts(&[noto(), unaliased, static_noto(400, false)]);
  assert_eq!(fonts.fallback_chain(0, &at(700)), vec![2, 1]);
}

#[test]
fn an_unknown_family_without_sans_matches_in_the_first_group() {
  let fonts = fonts(&[static_noto(400, false), static_noto(700, false)]);
  assert_eq!(fonts.resolve("No Such Font", &at(400)), Some(0));
  assert_eq!(fonts.resolve("No Such Font", &at(700)), Some(1));
}

#[test]
fn a_bold_run_shapes_on_the_familys_bold_file() {
  let platform = PlatformContext::new(vec![noto(), static_noto(400, false), static_noto(700, false)]);
  let run = |weight| RunStyle { font_family: "display".to_string(), ..style(weight) };
  let face_of = |weight| {
    let units = prepare_units(&platform, "Hamburg", &run(weight), &[], false, Fallback::Registered);
    units[0].glyphs.glyphs[0].face
  };
  assert_eq!(face_of(FontWeight::Regular), 1);
  assert_eq!(face_of(FontWeight::Bold), 2);
}

#[test]
fn an_italic_run_shapes_on_the_familys_italic_file() {
  let platform = PlatformContext::new(vec![noto(), static_noto(400, false), static_noto(400, true)]);
  let run =
    RunStyle { font_family: "display".to_string(), font_style: FontStyle::Italic, ..style(FontWeight::Regular) };
  let units = prepare_units(&platform, "Hamburg", &run, &[], false, Fallback::Registered);
  assert_eq!(units[0].glyphs.glyphs[0].face, 2);
}

// fvar's header fields (the axis array's offset, the axis count, a
// record's size) and an axis record's tag and min, default and max
// values, 16.16 fixed.
const FVAR_AXES_OFFSET: usize = 4;
const FVAR_AXIS_COUNT: usize = 8;
const FVAR_AXIS_SIZE: usize = 10;
const AXIS_MIN: usize = 4;
const AXIS_DEFAULT: usize = 8;
const AXIS_MAX: usize = 12;
const FIXED_ONE: u32 = 1 << 16;

// Noto Sans with its width axis renamed `ital` and ranged 0 to 1, default
// 1: ital 1 is the default (normal width) and ital 0 the axis's condensed
// end, so whether a run reached the axis shows in its advances.
fn italic_axis_noto() -> FontPayload {
  let mut bytes = NOTO_SANS.to_vec();
  let tables = u16::from_be_bytes([bytes[4], bytes[5]]) as usize;
  let read16 = |bytes: &[u8], at: usize| u16::from_be_bytes([bytes[at], bytes[at + 1]]) as usize;
  let fvar = (0..tables)
    .map(|i| TABLE_RECORDS + i * TABLE_RECORD_SIZE)
    .find(|&record| &bytes[record..record + 4] == b"fvar")
    .map(|record| {
      let field = record + RECORD_OFFSET;
      u32::from_be_bytes(bytes[field..field + 4].try_into().expect("four bytes")) as usize
    })
    .expect("Noto Sans has an fvar table");
  let axes = fvar + read16(&bytes, fvar + FVAR_AXES_OFFSET);
  let size = read16(&bytes, fvar + FVAR_AXIS_SIZE);
  let width = (0..read16(&bytes, fvar + FVAR_AXIS_COUNT))
    .map(|i| axes + i * size)
    .find(|&axis| &bytes[axis..axis + 4] == b"wdth")
    .expect("Noto Sans has a width axis");
  bytes[width..width + 4].copy_from_slice(b"ital");
  for (field, value) in [(AXIS_MIN, 0), (AXIS_DEFAULT, FIXED_ONE), (AXIS_MAX, FIXED_ONE)] {
    bytes[width + field..width + field + 4].copy_from_slice(&value.to_be_bytes());
  }
  FontPayload { alias: Some("display".to_string()), bytes: Cow::Owned(bytes) }
}

#[test]
fn an_italic_axis_draws_the_italic_instance() {
  let fonts = fonts(&[italic_axis_noto()]);
  let face = fonts.face(0).expect("face registered");
  assert_eq!(face.italic_setting(true), Some(1.0));
  assert_eq!(face.italic_setting(false), Some(0.0));
  assert!(!face.synthetic_italic(), "the axis slants, not the rasterizer");
  // The shaper instances the axis: the upright end is the narrow one.
  let shape = |italic| {
    let style = ShapeStyle { italic, ..shaping(SIZE, 0.0) };
    ShapedGlyphs::shape(&fonts, 0, "Hamburg", &style, Fallback::Faces(&[])).expect("shaped")
  };
  assert!(shape(true).metrics.advance > shape(false).metrics.advance);
  // So do the outlines a cell is made from.
  let o = face.glyph_id('o').expect("o");
  let cell = |italic| {
    let request = CellRequest {
      kind: CellKind::Mask { ppem: SIZE },
      weight: face.weight_setting(400),
      width: None,
      italic: face.italic_setting(italic),
      synthetic_bold: false,
      synthetic_italic: false,
      phase: 0.0,
      darken: 0.0,
      hint: Hint::Off,
      outline: 0.0,
      glyphs: vec![o],
    };
    Rasterizer::default().rasterize(face.bytes(), face.styles(), &request).expect("a font").remove(0)
  };
  assert!(cell(true).width > cell(false).width);

  // An italic axis covers both styles: it ties with an italic file, and
  // the first registered wins.
  let fonts = self::fonts(&[italic_axis_noto(), static_noto(400, true)]);
  let italic = FaceQuery { italic: true, ..FaceQuery::REGULAR };
  assert_eq!(fonts.resolve_exact("display", &italic), Some(0));
  assert_eq!(fonts.resolve_exact("display", &FaceQuery::REGULAR), Some(0));
}

#[test]
fn a_font_handle_takes_the_familys_file_for_its_weight() {
  let platform = PlatformContext::new(vec![noto(), static_noto(400, false), static_noto(700, false)]);
  let fonts = platform.glyphs();
  let run = RunStyle { font_family: "display".to_string(), ..style(FontWeight::Bold) };
  let kind = CellKind::Mask { ppem: SIZE };
  let mut handle = FontHandle::new(&fonts, run, kind, Hint::Off, FallbackChain::None, HANDLE_MAX_SIDE).expect("handle");
  let bold = fonts.face(2).expect("bold face");
  let keys = handle.keys(&[0], &[bold.glyph_id('g').expect("g")]).expect("keys");
  let requests = handle.requests(&fonts, &keys);
  assert!(Arc::ptr_eq(&requests[0].bytes, bold.bytes()), "the handle's face is the bold file");
}

#[test]
fn engine_carets_follow_the_cluster_map() {
  let platform = PlatformContext::new(vec![noto()]);
  let units = prepare_units(&platform, "ab", &style(FontWeight::Regular), &[], true, Fallback::Registered);
  let unit = &units[0];
  let stops = unit.carets.as_ref().expect("carets asked for");
  let glyphs = &unit.glyphs.glyphs;
  assert_eq!(stops.len(), 3, "start, after a, after b");
  assert_eq!(stops[0].x, 0.0);
  assert_eq!(stops[1].x, glyphs[1].x, "the stop after a is b's pen position");
  assert_eq!(stops[2].x, unit.metrics.advance, "the last stop is the advance");
}

#[test]
fn carets_cost_no_shaping_beyond_the_word() {
  let platform = PlatformContext::new(vec![noto()]);
  let before = platform.words().len();
  let units = prepare_units(&platform, "Hamburg", &style(FontWeight::Regular), &[], true, Fallback::Registered);
  assert_eq!(units[0].carets.as_ref().expect("carets").len(), "Hamburg".len() + 1);
  // The word itself; no grapheme prefixes.
  assert_eq!(platform.words().len() - before, 1);
}

#[test]
fn mask_cell_holds_the_glyph_coverage() {
  let fonts = fonts(&[noto()]);
  let face = fonts.face(0).expect("face");
  let shaped = shape_one(&fonts, "H", 32.0);
  let glyph = shaped.glyphs[0].id;
  let request = CellRequest {
    kind: CellKind::Mask { ppem: 32.0 },
    weight: face.weight_setting(400),
    width: None,
    italic: None,
    synthetic_bold: false,
    synthetic_italic: false,
    phase: 0.0,
    darken: 0.0,
    hint: Hint::Off,
    outline: 0.0,
    glyphs: vec![glyph],
  };
  let cells = Rasterizer::default().rasterize(&noto_bytes(), face.styles(), &request).expect("a font");
  assert_eq!(cells.len(), 1);
  let cell = &cells[0];
  assert!(cell.width > 0 && cell.height > 0);
  // One byte of coverage a texel, and an H has ink.
  assert_eq!(cell.pixels.len(), (cell.width * cell.height) as usize);
  assert_eq!(cell.bytes_per_texel(), 1);
  let ink: u32 = cell.pixels.iter().map(|&a| a as u32).sum();
  assert!(ink > 0);
  // The cell sits on the baseline: its top is above it by its height.
  assert!(cell.top > 0 && cell.top as u32 <= cell.height);
}

fn solid(glyph: u16, side: u32) -> Cell {
  Cell { key: glyph, width: side, height: side, left: 0, top: side as i32, pixels: vec![255; (side * side) as usize] }
}

#[test]
fn packer_places_and_pads_and_reports_dirty_cells() {
  let mut packer = AtlasPacker::new(CellKind::Mask { ppem: 16.0 }, 2048);
  assert_eq!(packer.insert(solid(1, 8)), InsertOutcome::Placed);
  let placed = packer.placement(1).expect("placed");
  assert_eq!((placed.width, placed.height), (8, 8));
  // The padding ring stays transparent around the cell; a mask atlas is
  // R8, one byte a texel.
  assert_eq!(packer.format(), TextureFormat::R8);
  let (w, _) = packer.size();
  let stride = w as usize;
  let texels = packer.texels();
  let left_of = (placed.y as usize) * stride + (placed.x as usize - 1);
  assert_eq!(texels[left_of], 0);
  let inside = (placed.y as usize) * stride + (placed.x as usize);
  assert_eq!(texels[inside], 255);
  // The dirty state names the cell; its upload is the placement without
  // the padding, whose texels are zero on the GPU already.
  assert_eq!(packer.take_dirty(), Some(Dirty::Cells(vec![1])), "cells, not a growth");
  let (at, pixels) = packer.cell_texels(1).expect("placed");
  assert_eq!(at, placed);
  assert_eq!(pixels, vec![255; 8 * 8]);
  assert!(packer.take_dirty().is_none(), "nothing changed since");
  // A second insert of the same glyph changes nothing.
  assert_eq!(packer.insert(solid(1, 8)), InsertOutcome::Placed);
  assert!(packer.take_dirty().is_none());
}

#[test]
fn an_rgba8_mask_atlas_expands_cells_to_premultiplied_white() {
  let mut packer = AtlasPacker::new(CellKind::Mask { ppem: 16.0 }, 2048).with_format(TextureFormat::Rgba8);
  assert_eq!(packer.texels().len(), 4 * AtlasPacker::<u16>::new(CellKind::Mask { ppem: 16.0 }, 2048).texels().len());
  let mut cell = solid(1, 4);
  // A gradient down the cell's first column, to see each byte land in its
  // own texel.
  for row in 0..4 {
    cell.pixels[row * 4] = row as u8 * 60;
  }
  assert_eq!(packer.insert(cell), InsertOutcome::Placed);
  let placed = packer.placement(1).expect("placed");
  let (w, _) = packer.size();
  let texels = packer.texels();
  for row in 0..4usize {
    let at = ((placed.y as usize + row) * w as usize + placed.x as usize) * 4;
    let value = row as u8 * 60;
    assert_eq!(&texels[at..at + 4], &[value; 4], "row {row}: the byte in every channel");
    assert_eq!(&texels[at + 4..at + 8], &[255; 4], "the next texel is solid");
  }
  // The cell's own upload is expanded the same way.
  let (_, before) = packer.cell_texels(1).expect("placed");
  for row in 0..4usize {
    assert_eq!(&before[row * 16..row * 16 + 4], &[row as u8 * 60; 4], "row {row} of the cell's upload");
  }
  // A repack (growth) keeps the expansion: the whole atlas holds the cell's
  // texels at its new placement.
  for glyph in 2..200u16 {
    packer.insert(solid(glyph, 100));
  }
  let moved = packer.placement(1).expect("kept");
  let (w, _) = packer.size();
  let texels = packer.texels();
  let mut after = Vec::new();
  for row in 0..4usize {
    let at = ((moved.y as usize + row) * w as usize + moved.x as usize) * 4;
    after.extend_from_slice(&texels[at..at + 16]);
  }
  assert_eq!(after, before, "the cell's texels moved with it");
}

#[test]
fn packer_grows_by_repacking_and_then_fills() {
  let mut packer = AtlasPacker::new(CellKind::Mask { ppem: 16.0 }, 1024);
  let (w0, h0) = packer.size();
  // Enough 100-texel cells to overflow the initial side; the first growth
  // moves everything.
  let mut grew = false;
  for glyph in 0..60u16 {
    match packer.insert(solid(glyph, 100)) {
      InsertOutcome::Moved => grew = true,
      InsertOutcome::Full { .. } => panic!("full before the cap"),
      InsertOutcome::Placed => {}
    }
  }
  assert!(grew);
  assert_ne!(packer.size(), (w0, h0));
  assert_eq!(packer.len(), 60);
  assert_eq!(packer.take_dirty(), Some(Dirty::Whole { resized: true }), "a growth is the whole atlas");
  // Every cell survived the repack with its pixels.
  let (w, _) = packer.size();
  let texels = packer.texels();
  for glyph in 0..60u16 {
    let p = packer.placement(glyph).expect("kept");
    let at = (p.y as usize) * w as usize + (p.x as usize);
    assert_eq!(texels[at], 255, "glyph {glyph} pixels moved with it");
  }
  // Past the cap the packer says Full and keeps what it has.
  let mut big = 1000u16;
  loop {
    match packer.insert(solid(big, 100)) {
      InsertOutcome::Full { .. } => break,
      _ => big += 1,
    }
    assert!(big < 2000, "an atlas capped at 1024 cannot hold that many");
  }
  assert_eq!(packer.size(), (1024, 1024));
  assert!(packer.placement(big).is_none());
}

#[test]
fn packer_insert_in_place_hands_back_what_does_not_fit_and_moves_nothing() {
  let mut packer = AtlasPacker::new(CellKind::Mask { ppem: 16.0 }, 1024);
  let side = packer.size();
  // 100-texel cells until the initial square refuses one: the refused cell
  // comes back, and nothing placed before it moved or grew.
  let mut glyph = 0u16;
  let refused = loop {
    match packer.insert_in_place(solid(glyph, 100)) {
      Ok(()) => glyph += 1,
      Err(cell) => break cell,
    }
    assert!(glyph < 100, "a 512 square holds fewer than a hundred 100-texel cells");
  };
  assert_eq!(refused.key, glyph);
  assert!(packer.placement(glyph).is_none());
  assert_eq!(packer.size(), side);
  let before: Vec<_> = (0..glyph).map(|g| packer.placement(g).expect("placed")).collect();
  assert!(matches!(packer.take_dirty(), Some(Dirty::Cells(_))), "placing in place is cells, not a repack");
  // A key already present is a no-op in place too.
  assert_eq!(packer.insert_in_place(solid(0, 100)), Ok(()));
  assert!(packer.take_dirty().is_none());
  for (g, placement) in before.iter().enumerate() {
    assert_eq!(packer.placement(g as u16).expect("kept"), *placement, "glyph {g} stayed put");
  }
  // The owner's frame start inserts the refused cell with growth allowed:
  // that is the one place cells move.
  assert_eq!(packer.insert(refused), InsertOutcome::Moved);
  assert_ne!(packer.size(), side);
  assert!(packer.placement(glyph).is_some());
}

// The distance-field cell checks: "H" at 48 texels per em with 8 texels of
// range, the sprite font's defaults.
const MSDF_PPEM: f32 = 48.0;
const MSDF_RANGE: f32 = 8.0;
// The field's byte value at an edge; inside reads above it.
const EDGE: u8 = 128;
// A stem's centre reads at least a texel of distance past the edge
// (255 / range above it, with room for the quantization).
const STEM_CENTRE_MIN: u8 = 160;
// The outermost texel of a cell is at least range / 2 - 1 texels from any
// ink, so at most 16 up the field, plus slack for the error correction.
const OUTSIDE_MAX: u8 = 24;
// The true field (alpha) against the median at an edge texel: both are
// 8-bit roundings of the same distance along a straight edge.
const FIELD_SLACK: i32 = 4;

/// The consumer's decode: the median of the three channels.
fn median(texel: &[u8]) -> u8 {
  let (r, g, b) = (texel[0], texel[1], texel[2]);
  r.max(g).min(r.min(g).max(b))
}

#[test]
fn msdf_cell_holds_the_glyph_as_a_field() {
  let fonts = fonts(&[noto()]);
  let face = fonts.face(0).expect("face");
  let shaped = shape_one(&fonts, "H", MSDF_PPEM);
  let request = CellRequest {
    kind: CellKind::Msdf { ppem: MSDF_PPEM, range: MSDF_RANGE },
    weight: face.weight_setting(400),
    width: None,
    italic: None,
    synthetic_bold: false,
    synthetic_italic: false,
    phase: 0.0,
    darken: 0.0,
    hint: Hint::Off,
    outline: 0.0,
    glyphs: vec![shaped.glyphs[0].id],
  };
  let cells = Rasterizer::default().rasterize(&noto_bytes(), face.styles(), &request).expect("a font");
  assert_eq!(cells.len(), 1);
  let cell = &cells[0];
  let (w, h) = (cell.width as usize, cell.height as usize);
  assert!(w > 0 && h > 0);
  assert_eq!(cell.pixels.len(), w * h * MSDF_BYTES_PER_TEXEL);
  assert_eq!(cell.bytes_per_texel(), MSDF_BYTES_PER_TEXEL);
  // The baseline runs through the cell: the box is padded below it.
  assert!(cell.top > 0 && (cell.top as usize) < h, "top {} in {h}", cell.top);
  let texel = |x: usize, y: usize| &cell.pixels[(y * w + x) * MSDF_BYTES_PER_TEXEL..][..MSDF_BYTES_PER_TEXEL];
  // The rim of the box is outside: the padding is half the range.
  for x in 0..w {
    assert!(median(texel(x, 0)) <= OUTSIDE_MAX && median(texel(x, h - 1)) <= OUTSIDE_MAX, "rim at x {x}");
  }
  for y in 0..h {
    assert!(median(texel(0, y)) <= OUTSIDE_MAX && median(texel(w - 1, y)) <= OUTSIDE_MAX, "rim at y {y}");
  }
  // A row above the crossbar crosses the two stems and nothing else: the
  // median rises through the edge twice, and along those straight edges the
  // true field agrees with it.
  let row = h / 4;
  let inside: Vec<bool> = (0..w).map(|x| median(texel(x, row)) > EDGE).collect();
  let stems = inside.windows(2).filter(|pair| !pair[0] && pair[1]).count();
  assert_eq!(stems, 2, "row {row}: {inside:?}");
  for x in 1..w {
    if inside[x] != inside[x - 1] {
      for t in [texel(x - 1, row), texel(x, row)] {
        assert!((t[3] as i32 - median(t) as i32).abs() <= FIELD_SLACK, "edge at x {x}: {t:?}");
      }
    }
  }
  let peak = (0..w).map(|x| median(texel(x, row))).max().expect("a row");
  assert!(peak >= STEM_CENTRE_MIN, "stem centre reads {peak}");
}

#[test]
fn blank_glyphs_are_empty_cells_that_take_no_atlas_space() {
  let fonts = fonts(&[noto()]);
  let face = fonts.face(0).expect("face");
  let space = shape_one(&fonts, " ", SIZE).glyphs[0].id;
  for kind in [CellKind::Mask { ppem: SIZE }, CellKind::Msdf { ppem: MSDF_PPEM, range: MSDF_RANGE }] {
    let request = CellRequest {
      kind,
      weight: face.weight_setting(400),
      width: None,
      italic: None,
      synthetic_bold: false,
      synthetic_italic: false,
      phase: 0.0,
      darken: 0.0,
      hint: Hint::Off,
      outline: 0.0,
      glyphs: vec![space],
    };
    let cells = Rasterizer::default().rasterize(&noto_bytes(), face.styles(), &request).expect("a font");
    assert_eq!(cells.len(), 1, "{kind:?}: a space is a cell, not a failure");
    assert_eq!((cells[0].width, cells[0].height), (0, 0), "{kind:?}");
    let mut packer = AtlasPacker::new(kind, 1024);
    assert_eq!(packer.insert(cells[0].clone()), InsertOutcome::Placed);
    assert_eq!(packer.placement(space).map(|p| (p.width, p.height)), Some((0, 0)));
    assert!(packer.take_dirty().is_none(), "{kind:?}: nothing to upload for a blank cell");
    assert!(packer.texels().iter().all(|&t| t == 0), "{kind:?}: a blank cell writes no texel");
  }
}

#[test]
fn packer_evicts_what_a_full_atlas_stopped_using() {
  // A cap at the initial side, so there is no room to grow: cells of 100
  // texels until the 512 square refuses one. Nothing is older than the
  // eviction age yet, so that refusal is a real Full.
  let mut packer = AtlasPacker::new(CellKind::Mask { ppem: 16.0 }, 512).with_eviction(2);
  packer.begin_frame(1);
  let mut glyph = 0u16;
  while packer.insert(solid(glyph, 100)) != (InsertOutcome::Full { moved: false }) {
    glyph += 1;
    assert!(glyph < 100, "a 512 square holds fewer than a hundred 100-texel cells");
  }
  let held = glyph;
  assert!(held >= 4, "the square holds a few: {held}");
  let kept = held / 2;
  // The first half keeps being used; the rest were last used at frame 1.
  for frame in [2, 4] {
    packer.begin_frame(frame);
    for glyph in 0..kept {
      assert!(packer.touch(glyph));
    }
  }
  // The unused cells are older than two frames: they go, the ones in use
  // stay, and the repack leaves the whole atlas new at the same size.
  assert_eq!(packer.insert(solid(held, 100)), InsertOutcome::Moved);
  for glyph in 0..kept {
    assert!(packer.placement(glyph).is_some(), "glyph {glyph} in use stays");
  }
  for glyph in kept..held {
    assert!(packer.placement(glyph).is_none(), "unused glyph {glyph} went");
  }
  assert!(packer.placement(held).is_some());
  assert_eq!(packer.size(), (512, 512));
  assert_eq!(packer.take_dirty(), Some(Dirty::Whole { resized: false }));
}

// The side of a 100-texel cell in the hold checks: a 512 square holds a
// couple of dozen.
const HOLD_CELL: u32 = 100;
// A key the hold checks hold before its cell lands, far past the fill ids.
const EARLY: u16 = 1000;

// Start `frame` and insert cells from `next` on until the atlas refuses
// one; whether any insert moved the cells. The refused id stays `next`.
fn fill_round(packer: &mut AtlasPacker<u16>, frame: u64, next: &mut u16) -> bool {
  packer.begin_frame(frame);
  let mut moved = false;
  loop {
    match packer.insert(solid(*next, HOLD_CELL)) {
      InsertOutcome::Full { moved: grew } => return moved || grew,
      InsertOutcome::Moved => moved = true,
      InsertOutcome::Placed => {}
    }
    *next += 1;
    assert!(*next < EARLY, "a 512 square holds fewer than a thousand 100-texel cells");
  }
}

#[test]
fn packer_keeps_held_cells_through_eviction_and_repack() {
  let mut packer = AtlasPacker::new(CellKind::Mask { ppem: 16.0 }, 512).with_eviction(1);
  // Glyph 0 held twice, 1 and 2 once, EARLY before its cell exists.
  for key in [0, 0, 1, 2, EARLY] {
    packer.hold(key);
  }
  let mut next = 0u16;
  assert!(!fill_round(&mut packer, 1, &mut next), "a first fill only places");
  let first = next;
  assert!(first > 3, "the square holds a few: {first}");
  // Two frames on, the unheld cells are past the grace: the held early key
  // lands by evicting them and repacking at the same size.
  packer.begin_frame(3);
  assert_eq!(packer.insert(solid(EARLY, HOLD_CELL)), InsertOutcome::Moved);
  assert_eq!(packer.size(), (512, 512));
  for key in 0..3 {
    assert!(packer.placement(key).is_some(), "held glyph {key} stays");
  }
  for key in 3..first {
    assert!(packer.placement(key).is_none(), "unheld glyph {key} went");
  }
  let mut evicted = packer.take_evicted();
  evicted.sort();
  assert_eq!(evicted, (3..first).collect::<Vec<_>>());
  fill_round(&mut packer, 3, &mut next);
  // The next round evicts that round's fills, never the early key, held
  // before it landed.
  let second = next;
  assert!(fill_round(&mut packer, 5, &mut next), "a full round evicts");
  assert!(packer.placement(EARLY).is_some(), "a hold before the cell protects it");
  assert!((first..second).all(|key| packer.placement(key).is_none()));
  // One release each: 1 and 2 are free, 0 keeps its second hold; releasing
  // an unheld key is a no-op.
  for key in [0, 1, 2, EARLY - 1] {
    packer.release(key);
  }
  fill_round(&mut packer, 7, &mut next);
  assert!(packer.placement(0).is_some(), "a counted hold keeps the cell");
  assert!(packer.placement(1).is_none() && packer.placement(2).is_none(), "released to zero, evicted");
  packer.release(0);
  fill_round(&mut packer, 9, &mut next);
  assert!(packer.placement(0).is_none(), "the last release frees it");
  assert!(packer.placement(EARLY).is_some());
}

// An eviction age no check below reaches: only `insert_now` evicts.
const NEVER_STALE: u64 = 1000;

// Cells a check inserts in its first frame, ahead of the round that fills
// the square in a later frame: the oldest cells, one of them held.
const OLD_CELLS: u16 = 4;

#[test]
fn packer_insert_now_evicts_the_least_recently_used_only_until_the_cell_fits() {
  let mut packer = AtlasPacker::new(CellKind::Mask { ppem: 16.0 }, 512).with_eviction(NEVER_STALE);
  packer.hold(0);
  // Frame 1: a few old cells; frame 2: the rest of the square.
  packer.begin_frame(1);
  for glyph in 0..OLD_CELLS {
    assert_eq!(packer.insert(solid(glyph, HOLD_CELL)), InsertOutcome::Placed);
  }
  let mut next = OLD_CELLS;
  assert!(!fill_round(&mut packer, 2, &mut next), "a first fill only places");
  let full = next;
  // Frame 3 uses one of frame 2's cells. Nothing is past the eviction
  // age, so a plain insert is refused and moves nothing.
  packer.begin_frame(3);
  assert!(packer.touch(OLD_CELLS + 1));
  assert_eq!(packer.insert(solid(next, HOLD_CELL)), InsertOutcome::Full { moved: false });
  // A cell the frame needs takes the room of one cell of the same size:
  // the least recently used that is not held (glyph 1, glyph 0 is held),
  // and nothing else.
  assert_eq!(packer.insert_now(solid(next, HOLD_CELL)), InsertOutcome::Moved);
  assert_eq!(packer.take_evicted(), vec![1]);
  assert!(packer.placement(next).is_some());
  for glyph in (0..full).filter(|&glyph| glyph != 1) {
    assert!(packer.placement(glyph).is_some(), "glyph {glyph} stays");
  }
  // Within the frame, what it inserted stays: the frame's own cells, the
  // one it touched and the held one are never taken, and a refusal is
  // what the frame gets once only they are left.
  let own = next;
  loop {
    next += 1;
    assert!(next < EARLY, "a 512 square holds fewer than a thousand 100-texel cells");
    if let InsertOutcome::Full { .. } = packer.insert_now(solid(next, HOLD_CELL)) {
      break;
    }
  }
  assert!((own..next).all(|key| packer.placement(key).is_some()), "the frame's own cells stay");
  assert!(packer.placement(0).is_some() && packer.placement(OLD_CELLS + 1).is_some());
}

// The cap of the growth-without-fit check: one doubling of each side
// past the initial 512.
const GROW_CAP: u32 = 1024;
// A cell almost the cap's side: it fits only in an empty atlas at the cap.
const NEAR_CAP_CELL: u32 = 1000;

#[test]
fn a_growth_whose_cell_still_does_not_fit_is_full_and_moved() {
  let mut packer = AtlasPacker::new(CellKind::Mask { ppem: 16.0 }, GROW_CAP);
  for glyph in 0..4u16 {
    assert_eq!(packer.insert(solid(glyph, HOLD_CELL)), InsertOutcome::Placed);
  }
  let before: Vec<_> = (0..4u16).map(|glyph| packer.placement(glyph)).collect();
  assert_eq!(packer.size(), (512, 512));
  packer.take_dirty();
  // Wider than the initial side, under the cap, but the cells already in
  // leave no room for it even at the cap: the growth repacked all the same.
  let outcome = packer.insert(solid(9, NEAR_CAP_CELL));
  assert_eq!(outcome, InsertOutcome::Full { moved: true });
  assert!(outcome.moved());
  assert_eq!(packer.size(), (GROW_CAP, GROW_CAP));
  let after: Vec<_> = (0..4u16).map(|glyph| packer.placement(glyph)).collect();
  assert!(after.iter().all(|p| p.is_some()), "the cells in it stay");
  assert!(after != before || packer.size() != (512, 512), "the cells moved or the atlas grew");
  assert_eq!(packer.take_dirty(), Some(Dirty::Whole { resized: true }));
  // At the cap with nothing to evict, the same refusal moves nothing.
  assert_eq!(packer.insert(solid(9, NEAR_CAP_CELL)), InsertOutcome::Full { moved: false });
}

// A job for glyph `glyph` of the Noto face of `fonts`, owned by `owner`.
fn cell_job(fonts: &FontSet, owner: u64, glyph: u16, done: Box<dyn FnOnce() + Send>) -> CellJob {
  let face = fonts.face(0).expect("face");
  let request = CellRequest {
    kind: CellKind::Mask { ppem: SIZE },
    weight: face.weight_setting(400),
    width: None,
    italic: None,
    synthetic_bold: false,
    synthetic_italic: false,
    phase: 0.0,
    darken: 0.0,
    hint: Hint::Off,
    outline: 0.0,
    glyphs: vec![glyph],
  };
  CellJob {
    owner,
    bytes: face.bytes().clone(),
    styles: face.styles().clone(),
    request,
    priority: JobPriority::Needed,
    done: Some(done),
  }
}

#[test]
fn a_cancelled_job_is_dropped_unmade_and_its_done_still_runs() {
  let fonts = fonts(&[noto()]);
  let glyph = shape_one(&fonts, "H", SIZE).glyphs[0].id;
  let worker = CellWorker::spawn("cells-cancel-check").expect("thread");
  // The first job's done holds the thread until the cancel is in, so the
  // second job is still queued when it arrives.
  let (go, wait) = std::sync::mpsc::channel::<()>();
  let first: Box<dyn FnOnce() + Send> = Box::new(move || {
    wait.recv_timeout(WORKER_WAIT).ok();
  });
  let second_done = Arc::new(AtomicBool::new(false));
  let flag = second_done.clone();
  let second: Box<dyn FnOnce() + Send> = Box::new(move || flag.store(true, Ordering::SeqCst));
  assert!(worker.submit(cell_job(&fonts, 1, glyph, first)));
  assert!(worker.submit(cell_job(&fonts, 2, glyph, second)));
  worker.cancel_owners(&[2]);
  go.send(()).expect("the first job waits");
  let start = Instant::now();
  while !second_done.load(Ordering::SeqCst) {
    assert!(start.elapsed() < WORKER_WAIT, "the cancelled job's done ran");
    std::thread::yield_now();
  }
  // Only the first job came back: the second was never made.
  let owners: Vec<u64> = worker.drain().iter().map(|batch| batch.owner).collect();
  assert_eq!(owners, vec![1]);
}

#[test]
fn phases_split_a_pen_position_into_a_pixel_and_a_third() {
  assert_eq!(split_phase(10.0), (10, 0));
  assert_eq!(split_phase(10.34), (10, 1));
  assert_eq!(split_phase(10.67), (10, 2));
  assert_eq!(split_phase(10.999), (10, PHASES - 1));
  assert_eq!(split_phase(-0.5), (-1, 1));
}

#[test]
fn a_mask_at_a_subpixel_phase_shifts_its_coverage() {
  let fonts = fonts(&[noto()]);
  let face = fonts.face(0).expect("face");
  let stem = shape_one(&fonts, "l", SIZE).glyphs[0].id;
  let request = |phase: f32| CellRequest {
    kind: CellKind::Mask { ppem: SIZE },
    weight: face.weight_setting(400),
    width: None,
    italic: None,
    synthetic_bold: false,
    synthetic_italic: false,
    phase,
    darken: 0.0,
    hint: Hint::Off,
    outline: 0.0,
    glyphs: vec![stem],
  };
  let mut rasterizer = Rasterizer::default();
  let whole = rasterizer.rasterize(&noto_bytes(), face.styles(), &request(0.0)).expect("a font").remove(0);
  let half = rasterizer.rasterize(&noto_bytes(), face.styles(), &request(0.5)).expect("a font").remove(0);
  // Half a pixel over, the stem's coverage spreads across its edge
  // columns instead of filling one: a different mask for the same glyph.
  assert_ne!(whole.pixels, half.pixels);
  let ink = |cell: &Cell| cell.pixels.iter().map(|&a| a as u32).sum::<u32>();
  assert!((ink(&whole) as i32 - ink(&half) as i32).abs() < ink(&whole) as i32 / 10, "the ink is the same");
}

// The outline widths of the silhouette test, in pixels: under half a pixel,
// where the letter and the line share the edge's pixels, and over it.
const SILHOUETTE_WIDTHS: [f32; 4] = [0.25, 0.4, 0.8, 3.0];
// How far a silhouette's mean width over the phases may sit from the
// letter's own plus the outline on both sides, in pixels.
const SILHOUETTE_TOLERANCE: f32 = 0.1;

#[test]
fn a_silhouette_is_the_letter_grown_by_the_outline() {
  let fonts = fonts(&[noto()]);
  let face = fonts.face(0).expect("face");
  let stem = shape_one(&fonts, "l", SIZE).glyphs[0].id;
  let mut rasterizer = Rasterizer::default();
  // The width of the upright "l", as the coverage of its middle row.
  let mut stem_width = |outline: f32, phase: f32| {
    let request = CellRequest {
      kind: CellKind::Mask { ppem: SIZE },
      weight: face.weight_setting(400),
      width: None,
      italic: None,
      synthetic_bold: false,
      synthetic_italic: false,
      phase,
      darken: 0.0,
      hint: Hint::Off,
      outline,
      glyphs: vec![stem],
    };
    let cell = rasterizer.rasterize(&noto_bytes(), face.styles(), &request).expect("a font").remove(0);
    let row = cell.height as usize / 2 * cell.width as usize;
    cell.pixels[row..row + cell.width as usize].iter().map(|&c| c as f32 / 255.0).sum::<f32>()
  };
  for outline in SILHOUETTE_WIDTHS {
    let grown: f32 = (0..PHASES)
      .map(|phase| phase as f32 / PHASES as f32)
      .map(|phase| stem_width(outline, phase) - stem_width(0.0, phase))
      .sum::<f32>()
      / PHASES as f32;
    assert!((grown - 2.0 * outline).abs() <= SILHOUETTE_TOLERANCE, "an outline of {outline} px a side adds {grown} px");
  }
}

// How much more ink a synthetic bold adds to a regular "l" at SIZE, at
// least: a 0.04 em outset per side on a stem about 0.09 em wide.
const SYNTHETIC_BOLD_INK_GAIN: f32 = 1.5;

#[test]
fn synthetic_bold_and_italic_restyle_the_outline() {
  let fonts = fonts(&[noto()]);
  let face = fonts.face(0).expect("face");
  let stem = shape_one(&fonts, "l", SIZE).glyphs[0].id;
  let request = |bold: bool, italic: bool| CellRequest {
    kind: CellKind::Mask { ppem: SIZE },
    weight: face.weight_setting(400),
    width: None,
    italic: None,
    synthetic_bold: bold,
    synthetic_italic: italic,
    phase: 0.0,
    darken: 0.0,
    hint: Hint::Off,
    outline: 0.0,
    glyphs: vec![stem],
  };
  let mut rasterizer = Rasterizer::default();
  let plain = rasterizer.rasterize(&noto_bytes(), face.styles(), &request(false, false)).expect("a font").remove(0);
  let bold = rasterizer.rasterize(&noto_bytes(), face.styles(), &request(true, false)).expect("a font").remove(0);
  let italic = rasterizer.rasterize(&noto_bytes(), face.styles(), &request(false, true)).expect("a font").remove(0);
  let ink = |cell: &Cell| cell.pixels.iter().map(|&a| a as u32).sum::<u32>() as f32;
  // Emboldened, the stem grows on every side and keeps its height within
  // the outset.
  assert!(ink(&bold) > ink(&plain) * SYNTHETIC_BOLD_INK_GAIN, "bold ink {} over {}", ink(&bold), ink(&plain));
  assert!(bold.width > plain.width && bold.height >= plain.height);
  // Slanted, the stem spans more columns with the same ink and height.
  assert!(italic.width > plain.width && italic.height == plain.height);
  assert!((ink(&italic) - ink(&plain)).abs() < ink(&plain) / 10.0, "italic ink {} vs {}", ink(&italic), ink(&plain));
}

// How long a unit test gives the worker to make a warm-up's cells.
const WORKER_WAIT: Duration = Duration::from_secs(10);

// The code points a warm-up covers, as the atlas counts them.
const PRINTABLE_ASCII: usize = 95;

// A regular 16 px style of the first face, unhinted.
fn style_key(size: f32) -> StyleKey {
  StyleKey::new(0, size, 400, 100.0, false, 0.0, Hint::Off)
}

// Land the worker's cells until nothing is queued, within WORKER_WAIT.
fn land_all(atlas: &mut TextAtlas) {
  let started = Instant::now();
  loop {
    atlas.land();
    if atlas.queued_cells() == 0 {
      return;
    }
    assert!(started.elapsed() < WORKER_WAIT, "the worker did not finish: {} cells queued", atlas.queued_cells());
    std::thread::sleep(Duration::from_millis(1));
  }
}

// The glyph ids of `text` on the first face.
fn glyph_ids(fonts: &FontSet, text: &str) -> Vec<u16> {
  shape_one(fonts, text, SIZE).glyphs.iter().map(|g| g.id).collect()
}

#[test]
fn warming_a_style_lands_its_ascii_at_every_phase_before_any_text_drew() {
  let fonts = fonts(&[noto()]);
  let mut atlas = TextAtlas::new(Arc::new(AtomicBool::new(false)));
  let style = style_key(SIZE);
  atlas.warm(&fonts, style);
  // Printable ASCII is 95 code points and the shipped face covers them:
  // 95 cells per phase queued on the worker, and warming again queues
  // nothing more.
  assert_eq!(atlas.queued_cells(), PRINTABLE_ASCII * PHASES as usize);
  atlas.warm(&fonts, style);
  assert_eq!(atlas.queued_cells(), PRINTABLE_ASCII * PHASES as usize);
  assert!(atlas.is_warmed(style));
  // The cells land in the packer whether or not a text has drawn yet (no
  // flush ran, so there is no texture): what a warmText at startup, under
  // a splash, relies on.
  land_all(&mut atlas);
  assert!(atlas.texture().is_none());
  for ch in ' '..='~' {
    let glyph = fonts.face(0).expect("face").glyph_id(ch).expect("covered");
    for phase in 0..PHASES {
      assert!(atlas.placement(style, phase, glyph).is_some(), "{ch:?} at phase {phase} landed");
    }
  }
  // A build over the warmed style finds every cell: nothing to make.
  let ids = glyph_ids(&fonts, "Warmed text");
  assert_eq!(atlas.ensure(&fonts, style, 0, &ids, true), 0);
}

// Two atlases that warm the same style lay its cells out alike: the
// packer places cells in the order they land, so a warm-up in an order of
// its own per atlas (a hash set's) would give each its own layout, and
// with it its own growths and moves.
#[test]
fn a_warm_up_lays_its_cells_out_alike_every_time() {
  let fonts = fonts(&[noto()]);
  let style = style_key(SIZE);
  let layout = || {
    let mut atlas = TextAtlas::new(Arc::new(AtomicBool::new(false)));
    atlas.warm(&fonts, style);
    land_all(&mut atlas);
    let mut placements = Vec::new();
    for ch in ' '..='~' {
      let glyph = fonts.face(0).expect("face").glyph_id(ch).expect("covered");
      for phase in 0..PHASES {
        let placement = atlas.placement(style, phase, glyph).expect("landed");
        placements.push((ch, phase, placement.x, placement.y));
      }
    }
    placements
  };
  assert_eq!(layout(), layout());
}

#[test]
fn a_warm_request_asks_for_the_frame_that_submits_it() {
  let latch = Arc::new(AtomicBool::new(false));
  let mut atlas = TextAtlas::new(latch.clone());
  let request = WarmRequest { face: 0, size: SIZE, weight: 500, stretch: 100.0, italic: false, text: None };
  atlas.request_warm(request.clone());
  assert!(latch.load(Ordering::Relaxed));
  // The same request again changes nothing.
  latch.store(false, Ordering::Relaxed);
  atlas.request_warm(request);
  assert!(!latch.load(Ordering::Relaxed));
}

#[test]
fn a_warm_request_with_a_text_lands_the_glyphs_it_shapes_to() {
  let fonts = fonts(&[noto()]);
  let mut atlas = TextAtlas::new(Arc::new(AtomicBool::new(false)));
  // Curly quotes, an accented letter and a ligature pair: glyphs no ASCII
  // warm-up makes, which a text warming the string gets at every phase.
  let text = "\u{201c}Caf\u{e9} office\u{201d}";
  let request =
    WarmRequest { face: 0, size: SIZE, weight: 400, stretch: 100.0, italic: false, text: Some(text.to_string()) };
  atlas.request_warm(request);
  atlas.begin_frame(&fonts, 1.0, 0.0, Hint::Off);
  let style = style_key(SIZE);
  assert!(atlas.is_warmed(style), "the style's ASCII is warmed beside the text");
  let ids = glyph_ids(&fonts, text);
  let ascii = glyph_ids(&fonts, "Cafe office");
  assert!(ids.iter().any(|id| !ascii.contains(id)), "the text shapes to glyphs outside ASCII");
  land_all(&mut atlas);
  for &id in &ids {
    for phase in 0..PHASES {
      assert!(atlas.placement(style, phase, id).is_some(), "glyph {id} at phase {phase} landed");
    }
  }
  // A build of the text over the warmed style finds every cell.
  assert_eq!(atlas.ensure(&fonts, style, 0, &ids, true), 0);
}

#[test]
fn a_build_makes_every_cell_it_lacks_in_the_frame() {
  let fonts = fonts(&[noto()]);
  let mut atlas = TextAtlas::new(Arc::new(AtomicBool::new(false)));
  // A cold style, nothing warmed, more glyphs than any budget: every cell
  // is in the atlas when ensure returns, at every phase asked for.
  let style = style_key(SIZE);
  let ids = glyph_ids(&fonts, "The quick brown fox jumps over the lazy dog, 0123456789.");
  for phase in 0..PHASES {
    assert_eq!(atlas.ensure(&fonts, style, phase, &ids, false), 0, "phase {phase}");
    for &id in &ids {
      assert!(atlas.placement(style, phase, id).is_some());
    }
  }
  // Without `warm` the first sight queued nothing; with it, the style's
  // ASCII goes to the worker minus what the build made.
  assert_eq!(atlas.queued_cells(), 0);
  assert!(!atlas.is_warmed(style));
  atlas.ensure(&fonts, style, 0, &ids, true);
  assert!(atlas.is_warmed(style));
  let distinct: std::collections::HashSet<u16> = ids.iter().copied().collect();
  assert_eq!(atlas.queued_cells(), PRINTABLE_ASCII * PHASES as usize - distinct.len() * PHASES as usize);
  // A big style grows the atlas past its initial side within the build:
  // still every cell placed, the earlier ones still there.
  let big = style_key(160.0);
  assert_eq!(atlas.ensure(&fonts, big, 0, &ids, false), 0);
  assert!(atlas.size().0 > 512 || atlas.size().1 > 512, "grew: {:?}", atlas.size());
  for &id in &ids {
    assert!(atlas.placement(big, 0, id).is_some());
    assert!(atlas.placement(style, 0, id).is_some());
  }
}

#[test]
fn an_eviction_forgets_the_style_was_warmed() {
  let fonts = fonts(&[noto()]);
  let mut atlas = TextAtlas::new(Arc::new(AtomicBool::new(false)));
  // The atlas capped at its initial side, so a few large cells fill it.
  atlas.set_texture_cap(512);
  let small = style_key(SIZE);
  atlas.begin_frame(&fonts, 1.0, 0.0, Hint::Off);
  atlas.warm(&fonts, small);
  land_all(&mut atlas);
  assert!(atlas.is_warmed(small));
  // Frames go by without a use of the small cells, past the eviction age.
  for _ in 0..200 {
    atlas.begin_frame(&fonts, 1.0, 0.0, Hint::Off);
  }
  // A build of large cells needs the room: the stale small cells go, and
  // the style is no longer warmed, so its next first sight warms again.
  let big = style_key(240.0);
  let ids = glyph_ids(&fonts, "ABCDEFGHIJKLMNOP");
  atlas.ensure(&fonts, big, 0, &ids, false);
  assert_eq!(atlas.size(), (512, 512));
  assert!(!atlas.is_warmed(small), "the eviction forgot the warm-up");
  atlas.warm(&fonts, small);
  assert!(atlas.queued_cells() > 0);
  assert!(atlas.is_warmed(small));
}

// The churn the side cap is checked under: a new style every step, with
// enough frames between steps that a style is past the eviction age (120
// frames) three steps after its last use.
const CHURN_STEPS: usize = 16;
const CHURN_FRAMES_PER_STEP: usize = 50;
// The first churn style's ppem and the growth per step.
const CHURN_FIRST_PPEM: f32 = 24.0;
const CHURN_PPEM_STEP: f32 = 4.0;

#[test]
fn the_side_cap_holds_the_atlas_under_a_churn_of_sizes_and_evicts_there() {
  let fonts = fonts(&[noto()]);
  let mut atlas = TextAtlas::new(Arc::new(AtomicBool::new(false)));
  // A policy cap of the initial side under a device that takes far more:
  // the policy wins.
  atlas.set_side_cap(512);
  atlas.set_texture_cap(16384);
  let ids = glyph_ids(&fonts, "0123456789abcdef");
  let first = style_key(CHURN_FIRST_PPEM);
  let mut last = first;
  for step in 0..CHURN_STEPS {
    let style = style_key(CHURN_FIRST_PPEM + step as f32 * CHURN_PPEM_STEP);
    for _ in 0..CHURN_FRAMES_PER_STEP {
      atlas.begin_frame(&fonts, 1.0, 0.0, Hint::Off);
    }
    // The live set fits at the cap: every cell placed, the stale ones
    // evicted to make the room.
    assert_eq!(atlas.ensure(&fonts, style, 0, &ids, false), 0, "step {step}");
    assert_eq!(atlas.size(), (512, 512), "step {step}");
    last = style;
  }
  // An early style is gone, the last one's cells all stand.
  assert!(atlas.placement(first, 0, ids[0]).is_none(), "the first style was evicted");
  for &id in &ids {
    assert!(atlas.placement(last, 0, id).is_some(), "glyph {id} of the last style");
  }
}

#[test]
fn the_device_limit_lowers_the_side_cap() {
  let fonts = fonts(&[noto()]);
  let mut atlas = TextAtlas::new(Arc::new(AtomicBool::new(false)));
  atlas.set_side_cap(4096);
  atlas.set_texture_cap(1024);
  // Large styles in one frame, nothing to evict: the atlas grows to the
  // device's side and no further.
  let ids = glyph_ids(&fonts, "ABCDEFGHIJKLMNOP");
  for ppem in [160.0, 200.0, 240.0, 280.0] {
    atlas.ensure(&fonts, style_key(ppem), 0, &ids, false);
    let (width, height) = atlas.size();
    assert!(width <= 1024 && height <= 1024, "at {ppem} ppem: {width}x{height}");
  }
  assert_eq!(atlas.size(), (1024, 1024), "grew to the device's side");
}

#[test]
fn the_generation_moves_with_the_cells_and_not_with_a_plain_insert() {
  let fonts = fonts(&[noto()]);
  let latch = Arc::new(AtomicBool::new(false));
  let mut atlas = TextAtlas::new(latch.clone());
  assert_eq!(atlas.generation(), 0);
  // Plain inserts into free room move no cell: the generation stands, and
  // no frame is asked for.
  let small = style_key(SIZE);
  let ids = glyph_ids(&fonts, "The quick brown fox jumps over the lazy dog, 0123456789.");
  assert_eq!(atlas.ensure(&fonts, small, 0, &ids, false), 0);
  assert_eq!(atlas.size(), (512, 512));
  assert_eq!(atlas.generation(), 0);
  assert!(!latch.load(Ordering::Relaxed));
  // A growth repacks every cell: the generation moves, and the frame that
  // re-records the texts is asked for.
  let big = style_key(160.0);
  assert_eq!(atlas.ensure(&fonts, big, 0, &ids, false), 0);
  assert!(atlas.size().0 > 512 || atlas.size().1 > 512, "grew: {:?}", atlas.size());
  let grown = atlas.generation();
  assert!(grown > 0);
  assert!(latch.swap(false, Ordering::Relaxed));
  // A font reset voids every cell: a move too.
  atlas.invalidate_fonts();
  assert_eq!(atlas.generation(), grown + 1);
}

#[test]
fn an_eviction_repack_moves_the_generation() {
  let fonts = fonts(&[noto()]);
  let mut atlas = TextAtlas::new(Arc::new(AtomicBool::new(false)));
  // Capped at its initial side, so a few large cells fill it.
  atlas.set_texture_cap(512);
  let small = style_key(SIZE);
  atlas.begin_frame(&fonts, 1.0, 0.0, Hint::Off);
  assert_eq!(atlas.ensure(&fonts, small, 0, &glyph_ids(&fonts, "abcdefghijklmnop"), false), 0);
  assert_eq!(atlas.generation(), 0);
  // Past the eviction age, large cells need the room: the stale small
  // cells go and the rest repack, at the same size.
  for _ in 0..200 {
    atlas.begin_frame(&fonts, 1.0, 0.0, Hint::Off);
  }
  atlas.ensure(&fonts, style_key(240.0), 0, &glyph_ids(&fonts, "ABCDEFGHIJKLMNOP"), false);
  assert_eq!(atlas.size(), (512, 512));
  assert!(atlas.generation() > 0, "the eviction repack moved the cells");
  // The small cells are gone: an eviction took them.
  let gone = glyph_ids(&fonts, "a")[0];
  assert!(atlas.placement(small, 0, gone).is_none());
}

// The ppem of the atlas-filling checks: a few dozen of its cells fill a
// 512 square.
const FILL_PPEM: f32 = 240.0;

#[test]
fn a_frame_takes_the_room_of_cells_an_earlier_frame_used() {
  let fonts = fonts(&[noto()]);
  let mut atlas = TextAtlas::new(Arc::new(AtomicBool::new(false)));
  atlas.set_side_cap(512);
  atlas.set_texture_cap(512);
  // Frame 1: style A fills the atlas (some of its glyphs do not fit).
  atlas.begin_frame(&fonts, 1.0, 0.0, Hint::Off);
  let a = style_key(FILL_PPEM);
  let a_ids = glyph_ids(&fonts, "ABCDEFGHIJKLMNOP");
  assert!(atlas.ensure(&fonts, a, 0, &a_ids, false) > 0, "style A overflows the square");
  // Frame 2, long before A's cells are stale: style B, which A's cells
  // left no room for, takes theirs, since this frame does not draw A.
  atlas.begin_frame(&fonts, 1.0, 0.0, Hint::Off);
  let b = style_key(FILL_PPEM + 1.0);
  let b_ids = glyph_ids(&fonts, "QRSTUV");
  assert_eq!(atlas.ensure(&fonts, b, 0, &b_ids, false), 0);
  assert_eq!(atlas.size(), (512, 512));
  for &id in &b_ids {
    assert!(atlas.placement(b, 0, id).is_some(), "glyph {id} of style B");
  }
}

#[test]
fn a_glyph_the_full_atlas_refused_is_made_at_its_next_use() {
  let fonts = fonts(&[noto()]);
  let mut atlas = TextAtlas::new(Arc::new(AtomicBool::new(false)));
  atlas.set_side_cap(512);
  atlas.set_texture_cap(512);
  // One frame whose own glyphs exceed the square: some miss.
  atlas.begin_frame(&fonts, 1.0, 0.0, Hint::Off);
  let style = style_key(FILL_PPEM);
  let ids = glyph_ids(&fonts, "ABCDEFGHIJKLMNOP");
  assert!(atlas.ensure(&fonts, style, 0, &ids, false) > 0, "one frame overflows the square");
  let missing: Vec<u16> = ids.iter().copied().filter(|&id| atlas.placement(style, 0, id).is_none()).collect();
  assert!(!missing.is_empty());
  // The refusal is not remembered: the next frame that draws only those
  // has them all.
  atlas.begin_frame(&fonts, 1.0, 0.0, Hint::Off);
  assert_eq!(atlas.ensure(&fonts, style, 0, &missing, false), 0);
}

// Frames an overflowing build repeats for: the atlas must have settled
// in the first two.
const SETTLE_FRAMES: usize = 4;

#[test]
fn an_overflow_settles_the_atlas_within_two_frames() {
  let fonts = fonts(&[noto()]);
  let mut atlas = TextAtlas::new(Arc::new(AtomicBool::new(false)));
  atlas.set_side_cap(512);
  atlas.set_texture_cap(512);
  // The same build every frame, whose own glyphs exceed the square.
  let style = style_key(FILL_PPEM);
  let ids = glyph_ids(&fonts, "ABCDEFGHIJKLMNOP");
  let mut generations = Vec::new();
  for frame in 0..SETTLE_FRAMES {
    atlas.begin_frame(&fonts, 1.0, 0.0, Hint::Off);
    assert!(atlas.ensure(&fonts, style, 0, &ids, false) > 0, "frame {frame} overflows");
    generations.push(atlas.generation());
  }
  // Past the first two frames the cells stand still: no move, so no text
  // re-records and nothing is re-made but the refused glyphs.
  assert!(generations[1..].iter().all(|&g| g == generations[1]), "{generations:?}");
}

#[test]
fn fallback_borrows_a_missing_glyph_from_the_next_covering_face() {
  let fonts = fonts(&[mono(), noto()]);
  let sans = fonts.face(1).expect("sans");
  // A character the mono face shapes to its notdef (its character map
  // lacks it and the shaper cannot compose it from parts either), that
  // the sans face covers and shapes as a cluster of its own after a letter
  // (a combining mark would merge into the cluster before it); found
  // rather than assumed, so a font update cannot rot the test.
  let sans_alone = self::fonts(&[noto()]);
  let own_cluster = |c: char| {
    ShapedGlyphs::shape(&sans_alone, 0, &format!("a{c}"), &shaping(SIZE, 0.0), Fallback::Faces(&[]))
      .is_some_and(|shaped| shaped.glyphs.iter().any(|g| g.cluster == 1 && g.id != 0))
  };
  let ch = (0x80u32..0x3000)
    .filter_map(char::from_u32)
    .find(|&c| {
      sans.glyph_id(c).is_some()
        && own_cluster(c)
        && ShapedGlyphs::shape(&fonts, 0, &c.to_string(), &shaping(SIZE, 0.0), Fallback::Faces(&[]))
          .is_some_and(|shaped| shaped.glyphs.iter().any(|g| g.id == 0))
    })
    .expect("the sans face covers something the mono face does not");
  let text = format!("a{ch}b");
  let with = ShapedGlyphs::shape(&fonts, 0, &text, &shaping(SIZE, 0.0), Fallback::Registered).expect("shaped");
  let without = ShapedGlyphs::shape(&fonts, 0, &text, &shaping(SIZE, 0.0), Fallback::Faces(&[])).expect("shaped");
  // The middle cluster (one glyph, or a base and its marks) comes from the
  // covering face; the letters around it stay on the primary.
  let middle = |shaped: &ShapedGlyphs| shaped.glyphs.iter().filter(|g| g.cluster == 1).copied().collect::<Vec<_>>();
  let borrowed = middle(&with);
  assert!(!borrowed.is_empty(), "{ch:?} shapes to something");
  assert!(borrowed.iter().all(|g| g.face == 1 && g.id != 0), "{ch:?} comes from the sans face: {borrowed:?}");
  assert!(with.glyphs.iter().filter(|g| g.cluster != 1).all(|g| g.face == 0 && g.id != 0));
  assert!(middle(&without).iter().all(|g| g.face == 0 && g.id == 0), "a font handle keeps the notdef");
  // The cluster map survives the splice: a caret stop per letter, the
  // third on b's pen, the last on the advance.
  let stops = with.caret_stops(&text);
  assert_eq!(stops.len(), 4);
  let b = with.glyphs.iter().find(|g| g.cluster as usize == 1 + ch.len_utf8()).expect("b's glyph");
  assert_eq!(stops[2].x, b.x);
  assert_eq!(stops[3].x, with.metrics.advance);
}

#[test]
fn whitespace_the_face_lacks_takes_the_space_advance() {
  let fonts = fonts(&[noto()]);
  let tab = shape_one(&fonts, "a\tb", SIZE);
  let space = shape_one(&fonts, "a b", SIZE);
  assert_eq!(tab.glyphs[1].id, space.glyphs[1].id, "a tab is the space glyph: blank, never a box");
  assert_eq!(tab.metrics.advance, space.metrics.advance);
  assert_eq!(tab.glyphs[2].x, space.glyphs[2].x);
}

#[test]
fn text_no_face_covers_keeps_the_notdef_box() {
  let fonts = fonts(&[noto(), mono()]);
  let text = format!("a{UNCOVERED}");
  let shaped = ShapedGlyphs::shape(&fonts, 0, &text, &shaping(SIZE, 0.0), Fallback::Registered).expect("shaped");
  assert_eq!(shaped.glyphs.len(), 2);
  assert_eq!((shaped.glyphs[1].face, shaped.glyphs[1].id), (0, 0));
  assert!(shaped.glyphs[1].advance > 0.0, "the notdef box has the font's notdef advance");
}

// Letter spacing on a three-letter word: px after every cluster.
const SPACING: f32 = 2.0;
// A condensed stretch inside the shipped Noto's width axis (62.5 to 100).
const CONDENSED: f32 = 75.0;
// How close a computed gamma ratio must come to the published float.
const RATIO_TOLERANCE: f32 = 1e-6;
// A stem darkening strength, em per side, for the key checks.
const DARKEN: f32 = 0.02;

#[test]
fn letter_spacing_adds_after_every_cluster() {
  let fonts = fonts(&[noto()]);
  let plain = shape_one(&fonts, "abc", SIZE);
  let spaced = ShapedGlyphs::shape(&fonts, 0, "abc", &shaping(SIZE, SPACING), Fallback::Faces(&[])).expect("shaped");
  assert_eq!(spaced.glyphs[0].x, plain.glyphs[0].x, "the first letter does not move");
  assert_eq!(spaced.glyphs[1].x, plain.glyphs[1].x + SPACING);
  assert_eq!(spaced.glyphs[2].x, plain.glyphs[2].x + 2.0 * SPACING);
  assert_eq!(spaced.metrics.advance, plain.metrics.advance + 3.0 * SPACING, "the last letter is spaced too");
  let stops = spaced.caret_stops("abc");
  assert_eq!(stops[1].x, spaced.glyphs[1].x, "carets follow the spaced pens");
  assert_eq!(stops[3].x, spaced.metrics.advance);
}

#[test]
fn the_width_axis_condenses_and_clamps() {
  let fonts = fonts(&[noto()]);
  let face = fonts.face(0).expect("face");
  assert_eq!(face.width_setting(CONDENSED), Some(CONDENSED), "the shipped Noto Sans has a width axis");
  assert_eq!(face.width_setting(150.0), Some(100.0), "a stretch past the axis clamps to it");
  let normal = shape_one(&fonts, "Hamburg", SIZE);
  let condensed = ShapedGlyphs::shape(
    &fonts,
    0,
    "Hamburg",
    &ShapeStyle { stretch: CONDENSED, ..shaping(SIZE, 0.0) },
    Fallback::Faces(&[]),
  )
  .expect("shaped");
  assert!(condensed.metrics.advance < normal.metrics.advance, "condensed advances are narrower");
  let widest = ShapedGlyphs::shape(
    &fonts,
    0,
    "Hamburg",
    &ShapeStyle { stretch: 150.0, ..shaping(SIZE, 0.0) },
    Fallback::Faces(&[]),
  )
  .expect("shaped");
  assert_eq!(widest.metrics.advance, normal.metrics.advance, "clamped to normal");
}

#[test]
fn directwrite_gamma_ratios_match_the_published_defaults() {
  // The 1.8 ratios dwrite_helpers.hlsl documents, and the table's clamp.
  let policy = CoveragePolicy { mode: CoverageMode::DirectWrite, gamma: 1.8, ..CoveragePolicy::default() };
  let expected = [0.148054421, -0.894594550, 1.47590804, -0.324668258];
  for (got, want) in policy.gamma_ratios().iter().zip(expected) {
    assert!((got - want).abs() < RATIO_TOLERANCE, "{got} vs {want}");
  }
  let low = CoveragePolicy { gamma: 0.5, ..policy };
  assert_eq!(low.gamma_ratios(), [0.0; 4], "below the table is gamma 1.0: no correction");
  let high = CoveragePolicy { gamma: 3.0, ..policy };
  let top = CoveragePolicy { gamma: 2.2, ..policy };
  assert_eq!(high.gamma_ratios(), top.gamma_ratios(), "above the table is its last row");
}

#[test]
fn text_rendering_darkening_follows_the_display_scale_unless_set() {
  let rendering = TextRendering::default();
  assert_eq!(rendering.darken_em(2.0), 0.0, "no darkening at 2x");
  let set = TextRendering { darken: Some(DARKEN), ..rendering };
  assert_eq!(set.darken_em(2.0), DARKEN, "a set strength applies at any scale");
  assert_eq!(set.darken_em(1.0), DARKEN);
  let plain = StyleKey::new(0, SIZE, 400, 100.0, false, 0.0, Hint::Off);
  let darkened = StyleKey::new(0, SIZE, 400, 100.0, false, DARKEN, Hint::Off);
  assert_ne!(plain, darkened, "darkening is part of the cell's identity");
  assert_eq!(darkened.darken_em(), DARKEN);
  let hinted = StyleKey::new(0, SIZE, 400, 100.0, false, 0.0, Hint::Light);
  assert_ne!(plain, hinted, "hinting is part of the cell's identity");
  assert_eq!(rendering.hint_at(1.0), Hint::Light, "light hinting at 1x by default");
  assert_eq!(rendering.hint_at(2.0), Hint::Off, "unhinted at 2x by default");
  let full = TextRendering { hint: Some(Hint::Full), ..rendering };
  assert_eq!(full.hint_at(2.0), Hint::Full, "a set mode applies at any scale");
  assert_eq!(TextRendering { hint: Some(Hint::Off), ..rendering }.hint_at(1.0), Hint::Off);
}

// A size whose cap height lands mid-row unhinted (Noto Sans's 0.714 em is
// 8.57 px at 12 px) and on the row above it hinted (9 px).
const HINT_SIZE: f32 = 12.0;
// The share of a full row's ink the top row holds at most when the cap
// height crosses it part-way (0.57 of the row at 12 px).
const PARTIAL_ROW_SHARE: f32 = 0.75;

#[test]
fn hinting_snaps_the_cap_height_to_a_pixel_row() {
  let fonts = fonts(&[noto()]);
  let face = fonts.face(0).expect("face");
  let glyph = shape_one(&fonts, "H", HINT_SIZE).glyphs[0].id;
  let request = |hint: Hint| CellRequest {
    kind: CellKind::Mask { ppem: HINT_SIZE },
    weight: face.weight_setting(400),
    width: None,
    italic: None,
    synthetic_bold: false,
    synthetic_italic: false,
    phase: 0.0,
    darken: 0.0,
    hint,
    outline: 0.0,
    glyphs: vec![glyph],
  };
  let mut rasterizer = Rasterizer::default();
  let plain = rasterizer.rasterize(&noto_bytes(), face.styles(), &request(Hint::Off)).expect("a font").remove(0);
  let hinted = rasterizer.rasterize(&noto_bytes(), face.styles(), &request(Hint::Light)).expect("a font").remove(0);
  let full = rasterizer.rasterize(&noto_bytes(), face.styles(), &request(Hint::Full)).expect("a font").remove(0);
  // The ink per row, top first: the two stems' coverage, which the light
  // mode leaves alone horizontally, so rows the stems span whole read the
  // same and a row the cap height crosses reads a share of that.
  let rows = |cell: &Cell| -> Vec<u32> {
    cell.pixels.chunks(cell.width as usize).map(|row| row.iter().map(|&a| a as u32).sum()).collect()
  };
  let (plain_rows, hinted_rows) = (rows(&plain), rows(&hinted));
  assert!(
    (plain_rows[0] as f32) < plain_rows[1] as f32 * PARTIAL_ROW_SHARE,
    "unhinted, the cap height crosses the top row: {plain_rows:?}"
  );
  assert_eq!(hinted_rows[0], hinted_rows[1], "hinted, the top row is as full as the one below: {hinted_rows:?}");
  // The light mode moves points vertically only: the box keeps its width.
  assert_eq!((hinted.width, hinted.left), (plain.width, plain.left), "x extents untouched");
  assert!(hinted.top > 0 && hinted.top as u32 <= hinted.height);
  // The full mode puts the stems on whole pixels: above the crossbar the
  // H's two stems are two solid columns and nothing else, where the light
  // mode's stems straddle two columns each.
  let top_row = |cell: &Cell| -> Vec<u8> { cell.pixels[..cell.width as usize].to_vec() };
  let top_row_solid = |cell: &Cell| -> usize { top_row(cell).iter().filter(|&&a| a == u8::MAX).count() };
  assert_eq!(top_row_solid(&hinted), 0, "light stems straddle columns: {:?}", top_row(&hinted));
  assert_eq!(top_row_solid(&full), 2, "full stems are two solid columns: {:?}", top_row(&full));
  assert!(top_row(&full).iter().all(|&a| a == 0 || a == u8::MAX), "and nothing between: {:?}", top_row(&full));
}

// The whole-pixel growth of a synthetic bold's 0.04 em outset per side at
// SIZE: 1.28 px of growth rounds to one column (and one row).
const SNAPPED_OUTSET_PIXELS: u32 = 1;

#[test]
fn a_synthetic_outset_grows_a_hinted_axis_by_whole_pixels() {
  let fonts = fonts(&[noto()]);
  let face = fonts.face(0).expect("face");
  let stem = shape_one(&fonts, "l", SIZE).glyphs[0].id;
  let request = |bold: bool, hint: Hint| CellRequest {
    kind: CellKind::Mask { ppem: SIZE },
    weight: face.weight_setting(400),
    width: None,
    italic: None,
    synthetic_bold: bold,
    synthetic_italic: false,
    phase: 0.0,
    darken: 0.0,
    hint,
    outline: 0.0,
    glyphs: vec![stem],
  };
  let mut rasterizer = Rasterizer::default();
  let mut cell = |bold: bool, hint: Hint| {
    rasterizer.rasterize(&noto_bytes(), face.styles(), &request(bold, hint)).expect("a font").remove(0)
  };
  // Full: the stem keeps its snapped left edge and is one whole column
  // wider, still solid columns and nothing between.
  let (plain, bold) = (cell(false, Hint::Full), cell(true, Hint::Full));
  let middle = |cell: &Cell| -> Vec<u8> {
    let row = cell.height as usize / 2;
    cell.pixels[row * cell.width as usize..][..cell.width as usize].to_vec()
  };
  let solid = |row: &[u8]| row.iter().filter(|&&a| a == u8::MAX).count() as u32;
  assert!(middle(&bold).iter().all(|&a| a == 0 || a == u8::MAX), "full bold stem is solid: {:?}", middle(&bold));
  assert_eq!(solid(&middle(&bold)), solid(&middle(&plain)) + SNAPPED_OUTSET_PIXELS, "one column wider");
  assert_eq!(bold.left, plain.left, "the left edge stays on its column");
  assert_eq!(bold.height, plain.height + SNAPPED_OUTSET_PIXELS, "and one row taller");
  // Light: the vertical growth is the same whole row, the horizontal one
  // the exact outset (the stem straddles columns as before).
  let (plain, bold) = (cell(false, Hint::Light), cell(true, Hint::Light));
  assert_eq!(bold.height, plain.height + SNAPPED_OUTSET_PIXELS, "light: one row taller");
  assert!(bold.width > plain.width, "and wider by the outset");
  // Unhinted, nothing is rounded: the box grows by the outset rounded out
  // to texels either way, so only the ink tells, and it has no step in it.
  let (plain, bold) = (cell(false, Hint::Off), cell(true, Hint::Off));
  assert!(bold.width > plain.width && bold.height > plain.height);
}

// The font handle (glyphs/font_handle.rs): its explicit fallback chain,
// its (face, glyph) cells and their parity with a `<text>`'s. Registered
// mono first, so mono is face 0, sans 1 and serif 2.
fn handle_platform() -> PlatformContext {
  PlatformContext::new(vec![mono(), noto(), serif()])
}

// The faces of `handle_platform` by registration.
const MONO: FaceId = 0;
const SANS: FaceId = 1;
const SERIF: FaceId = 2;
// The growth cap of a handle's atlas in these checks.
const HANDLE_MAX_SIDE: u32 = 2048;

// A regular style of `family` at SIZE.
fn family_style(family: &str) -> RunStyle {
  RunStyle { font_family: family.to_string(), ..style(FontWeight::Regular) }
}

// A mask handle over `family` with `chain`, unhinted.
fn handle(platform: &PlatformContext, family: &str, chain: FallbackChain<'_>) -> Result<FontHandle, String> {
  let kind = CellKind::Mask { ppem: SIZE };
  FontHandle::new(&platform.glyphs(), family_style(family), kind, Hint::Off, chain, HANDLE_MAX_SIDE)
}

fn names(list: &[&str]) -> Vec<String> {
  list.iter().map(|s| s.to_string()).collect()
}

// A character the face `primary` shapes to its notdef as a cluster of its
// own after a letter, and every face of `lenders` covers: found rather
// than assumed, so a font update cannot rot the tests.
fn lacked_char(fonts: &FontSet, primary: FaceId, lenders: &[FaceId]) -> char {
  (0x80u32..0x20000)
    .filter_map(char::from_u32)
    .find(|&c| {
      lenders.iter().all(|&id| fonts.face(id).is_some_and(|f| f.glyph_id(c).is_some()))
        && ShapedGlyphs::shape(fonts, primary, &format!("a{c}"), &shaping(SIZE, 0.0), Fallback::Faces(&[]))
          .is_some_and(|shaped| shaped.glyphs.iter().any(|g| g.cluster == 1 && g.id == 0))
    })
    .expect("the lenders cover something the primary does not")
}

// The (face index, glyph id) pairs a handle prepares `text` to.
fn prepared_pairs(platform: &PlatformContext, handle: &FontHandle, text: &str) -> Vec<(usize, u16)> {
  let columns = handle.prepare(platform, text, handle.style(), false).expect("current fonts");
  let table = columns.glyphs.expect("a handle prepares glyphs");
  table.face.iter().copied().zip(table.id.iter().copied()).collect()
}

#[test]
fn a_handle_borrows_only_from_its_chain() {
  let platform = handle_platform();
  let ch = lacked_char(&platform.glyphs(), MONO, &[SANS]);
  let text = ch.to_string();
  let chained = handle(&platform, "mono", FallbackChain::Names(&names(&["sans"]))).expect("handle");
  assert_eq!(chained.families(), ["Noto Sans Mono", "Noto Sans"]);
  let borrowed = prepared_pairs(&platform, &chained, &text);
  assert!(!borrowed.is_empty());
  assert!(borrowed.iter().all(|&(face, id)| face == 1 && id != 0), "{ch:?} comes from the chain: {borrowed:?}");
  // The same text with no chain, through the same word cache: the cache
  // keys on the chain, so this is the primary's notdef, not the word the
  // chained handle shaped.
  let alone = handle(&platform, "mono", FallbackChain::None).expect("handle");
  assert_eq!(alone.families().len(), 1);
  assert_eq!(prepared_pairs(&platform, &alone, &text), vec![(0, 0)]);
  // A character no face covers is the primary's notdef either way.
  let uncovered = UNCOVERED.to_string();
  assert_eq!(prepared_pairs(&platform, &chained, &uncovered), vec![(0, 0)]);
  assert_eq!(prepared_pairs(&platform, &alone, &uncovered), vec![(0, 0)]);
}

#[test]
fn a_handles_chain_order_decides_the_lender() {
  let platform = handle_platform();
  let fonts = platform.glyphs();
  let ch = lacked_char(&fonts, MONO, &[SANS, SERIF]);
  let text = ch.to_string();
  for (order, lender) in [(["sans", "serif"], SANS), (["serif", "sans"], SERIF)] {
    let handle = handle(&platform, "mono", FallbackChain::Names(&names(&order))).expect("handle");
    let pairs = prepared_pairs(&platform, &handle, &text);
    let face = fonts.face(lender).expect("lender");
    assert_eq!(pairs, vec![(1, face.glyph_id(ch).expect("covered"))], "{order:?}");
    assert_eq!(handle.families()[1], face.family());
  }
}

#[test]
fn a_registered_chain_lends_what_a_text_borrows() {
  let platform = handle_platform();
  let fonts = platform.glyphs();
  let ch = lacked_char(&fonts, MONO, &[SANS]);
  let handle = handle(&platform, "mono", FallbackChain::Registered).expect("handle");
  // Every other registered face, roles first.
  assert_eq!(handle.families().len(), 3);
  let text =
    ShapedGlyphs::shape(&fonts, MONO, &ch.to_string(), &shaping(SIZE, 0.0), Fallback::Registered).expect("shaped");
  let pairs = prepared_pairs(&platform, &handle, &ch.to_string());
  assert_eq!(pairs.len(), text.glyphs.len());
  for (&(face, id), glyph) in pairs.iter().zip(&text.glyphs) {
    assert!(face > 0, "{ch:?} is borrowed");
    assert_eq!(handle.families()[face], fonts.face(glyph.face).expect("face").family());
    assert_eq!(id, glyph.id);
  }
}

#[test]
fn a_handle_refuses_unknown_primary_and_bad_chains() {
  let platform = handle_platform();
  let fails = |family: &str, chain: &[&str]| handle(&platform, family, FallbackChain::Names(&names(chain))).is_err();
  assert!(fails("No Such Font", &[]), "an unknown primary is refused, not substituted");
  assert!(fails("mono", &["No Such Font"]), "an unregistered chain entry");
  assert!(fails("mono", &["Noto Sans Mono"]), "the primary in its own chain");
  assert!(fails("mono", &["sans", "Noto Sans"]), "a face twice in the chain");
  assert!(!fails("Noto Sans Mono", &["sans", "serif"]));
}

#[test]
fn a_handle_requests_per_face_and_lands_what_the_rasterizer_made() {
  let platform = handle_platform();
  let fonts = platform.glyphs();
  let ch = lacked_char(&fonts, MONO, &[SANS]);
  let mut handle = handle(&platform, "mono", FallbackChain::Names(&names(&["sans"]))).expect("handle");
  let a = fonts.face(MONO).expect("mono").glyph_id('a').expect("a");
  let b = fonts.face(MONO).expect("mono").glyph_id('b').expect("b");
  let lent = fonts.face(SANS).expect("sans").glyph_id(ch).expect("covered");
  let keys = handle.keys(&[0, 1, 0, 0], &[a, lent, b, a]).expect("keys");
  let requests = handle.requests(&fonts, &keys);
  // One request per face, each glyph once, with that face's bytes.
  assert_eq!(requests.len(), 2);
  assert_eq!((requests[0].face, requests[0].request.glyphs.clone()), (0, vec![a, b]));
  assert_eq!((requests[1].face, requests[1].request.glyphs.clone()), (1, vec![lent]));
  assert!(Arc::ptr_eq(&requests[0].bytes, fonts.face(MONO).expect("mono").bytes()));
  assert!(Arc::ptr_eq(&requests[1].bytes, fonts.face(SANS).expect("sans").bytes()));
  let mut rasterizer = Rasterizer::default();
  let made: Vec<(usize, CellsDone)> = requests
    .iter()
    .map(|r| {
      let cells = rasterizer.rasterize(&r.bytes, &r.styles, &r.request).expect("rasterized");
      (r.face, CellsDone { owner: 0, cells, failed: Vec::new() })
    })
    .collect();
  for r in &requests {
    handle.mark_requested(r.face, &r.request.glyphs);
  }
  assert!(!handle.settled(&keys));
  for (face, done) in made {
    handle.land(face, done);
  }
  assert!(handle.settled(&keys));
  assert!(handle.placement(0, a).is_some() && handle.placement(1, lent).is_some());
  assert!(handle.placement(2, a).is_none(), "a face index outside the chain");
  assert!(handle.requests(&fonts, &keys).is_empty(), "nothing left to make");
  // The pairs are checked: lengths, face indices and glyph ids.
  assert!(handle.keys(&[0], &[]).is_err());
  assert!(handle.keys(&[2], &[a]).is_err());
}

#[test]
fn a_handle_fails_a_glyph_whose_face_is_gone() {
  let platform = handle_platform();
  let mut handle = handle(&platform, "mono", FallbackChain::Names(&names(&["sans"]))).expect("handle");
  // The registered set without the lending face (sans is face 1 of the
  // handle's platform) and with the very mono face: the lent glyph cannot
  // be made, and fails rather than waiting forever.
  let mut shrunk = FontSet::default();
  let mono_bytes = platform.glyphs().face(MONO).expect("mono").bytes().clone();
  shrunk.register(mono_bytes, Some("mono")).expect("registered");
  let keys = handle.keys(&[0, 1], &[1, 1]).expect("keys");
  let requests = handle.requests(&shrunk, &keys);
  assert_eq!(requests.len(), 1);
  assert_eq!(requests[0].face, 0);
  handle.mark_requested(0, &requests[0].request.glyphs);
  assert!(handle.settled(&keys[1..]), "the gone face's glyph settled as failed");
  assert!(handle.placement(1, 1).is_none());
}

#[test]
fn a_handle_over_replaced_fonts_errs_and_fails_its_requests() {
  let platform = handle_platform();
  let mut handle = handle(&platform, "mono", FallbackChain::Names(&names(&["sans"]))).expect("handle");
  // The same payloads registered again (what a font reset does): equal
  // names and ids, other faces, so the handle is stale.
  let replaced = handle_platform();
  let err = handle.prepare(&replaced, "a", handle.style(), false).expect_err("a stale handle errs");
  assert!(err.contains("create the font again"), "{err}");
  let keys = handle.keys(&[0, 1], &[1, 1]).expect("keys");
  assert!(handle.requests(&replaced.glyphs(), &keys).is_empty());
  assert!(handle.settled(&keys), "its requests settle as failed");
}

// The full-atlas check: a cap at which a handful of large cells fill the
// atlas.
const FULL_MAX_SIDE: u32 = 128;
const FULL_PPEM: f32 = 96.0;

#[test]
fn a_full_handle_atlas_fails_what_does_not_fit() {
  let platform = handle_platform();
  let fonts = platform.glyphs();
  let kind = CellKind::Mask { ppem: FULL_PPEM };
  let style = family_style("mono");
  let mut handle = FontHandle::new(&fonts, style, kind, Hint::Off, FallbackChain::None, FULL_MAX_SIDE).expect("handle");
  let face = fonts.face(MONO).expect("mono");
  let ids: Vec<u16> = "ABCDEFGHIJKLMNOP".chars().map(|c| face.glyph_id(c).expect("covered")).collect();
  let keys = handle.keys(&vec![0; ids.len()], &ids).expect("keys");
  let requests = handle.requests(&fonts, &keys);
  let r = &requests[0];
  let cells = Rasterizer::default().rasterize(&r.bytes, &r.styles, &r.request).expect("made");
  handle.mark_requested(0, &r.request.glyphs);
  handle.land(0, CellsDone { owner: 0, cells, failed: Vec::new() });
  assert_eq!(handle.size(), (FULL_MAX_SIDE, FULL_MAX_SIDE));
  let missing: Vec<u16> = ids.iter().copied().filter(|&id| handle.placement(0, id).is_none()).collect();
  assert!(!missing.is_empty(), "the cap holds fewer cells than asked for");
  assert!(missing.len() < ids.len(), "some cells fit");
  // What did not fit is failed: the request settles, nothing is asked again.
  assert!(handle.settled(&keys));
  assert!(handle.requests(&fonts, &keys).is_empty());
}

// Make and land the cells `keys` lack on `handle`, as the owner's worker
// would, in the current frame.
fn land_keys(handle: &mut FontHandle, fonts: &FontSet, keys: &[GlyphKey]) {
  let mut rasterizer = Rasterizer::default();
  for r in handle.requests(fonts, keys) {
    let cells = rasterizer.rasterize(&r.bytes, &r.styles, &r.request).expect("made");
    handle.mark_requested(r.face, &r.request.glyphs);
    handle.land(r.face, CellsDone { owner: 0, cells, failed: Vec::new() });
  }
}

#[test]
fn a_full_handle_atlas_evicts_what_nobody_holds_and_counts_the_move() {
  let platform = handle_platform();
  let fonts = platform.glyphs();
  let kind = CellKind::Mask { ppem: FULL_PPEM };
  let mut handle =
    FontHandle::new(&fonts, family_style("mono"), kind, Hint::Off, FallbackChain::None, FULL_MAX_SIDE).expect("handle");
  assert_eq!(handle.max_side(), FULL_MAX_SIDE);
  let face = fonts.face(MONO).expect("mono");
  let id = |c: char| face.glyph_id(c).expect("covered");
  let key = |c: char| GlyphKey { face: 0, glyph: id(c) };
  let batch: Vec<GlyphKey> = "ABCDEFGHIJKLMNOP".chars().map(key).collect();
  assert_eq!(handle.state(&fonts, 0, batch[0].glyph), CellState::Absent);
  assert_eq!(handle.state(&fonts, 1, batch[0].glyph), CellState::Absent, "a face outside the chain");
  handle.tick();
  let requests = handle.requests(&fonts, &batch);
  handle.mark_requested(0, &requests[0].request.glyphs);
  assert_eq!(handle.state(&fonts, 0, batch[0].glyph), CellState::Pending);
  // One batch in one frame: what does not fit fails, it never evicts its
  // own siblings.
  let cells =
    Rasterizer::default().rasterize(&requests[0].bytes, &requests[0].styles, &requests[0].request).expect("made");
  handle.land(0, CellsDone { owner: 0, cells, failed: Vec::new() });
  assert_eq!(handle.size(), (FULL_MAX_SIDE, FULL_MAX_SIDE));
  assert_eq!(handle.moves(), 0, "at the cap from the start: no growth, no eviction");
  let placed: Vec<GlyphKey> = batch.iter().copied().filter(|k| handle.placement(0, k.glyph).is_some()).collect();
  assert!(!placed.is_empty() && placed.len() < batch.len());
  assert_eq!(handle.state(&fonts, 0, placed[0].glyph), CellState::Ready);
  let refused = batch.iter().copied().find(|k| !placed.contains(k)).expect("one refused");
  assert_eq!(handle.state(&fonts, 0, refused.glyph), CellState::Full);
  // Past the grace, nobody holds the batch: a new glyph evicts it, and the
  // repack at the same size is a move.
  handle.tick();
  handle.tick();
  land_keys(&mut handle, &fonts, &[key('Q')]);
  assert_eq!(handle.state(&fonts, 0, id('Q')), CellState::Ready);
  assert_eq!(handle.moves(), 1);
  assert_eq!(handle.size(), (FULL_MAX_SIDE, FULL_MAX_SIDE));
  assert!(placed.iter().all(|k| handle.state(&fonts, 0, k.glyph) == CellState::Absent), "evicted is absent");
  assert_eq!(handle.requests(&fonts, &placed[..1]).len(), 1, "an evicted glyph is made again on request");
  // Held cells stay: fill the atlas holding every cell, past the grace,
  // and the next glyph fails full with nothing to evict and nothing moved.
  let mut held = vec![key('Q')];
  handle.hold(&held);
  let mut letters = "RSTUVWXY".chars();
  let refused = loop {
    let next = key(letters.next().expect("the cap holds fewer than eight more"));
    handle.hold(&[next]);
    held.push(next);
    handle.tick();
    handle.tick();
    land_keys(&mut handle, &fonts, &[next]);
    if handle.state(&fonts, 0, next.glyph) == CellState::Full {
      break next;
    }
  };
  assert!(held.iter().filter(|&&k| k != refused).all(|k| handle.state(&fonts, 0, k.glyph) == CellState::Ready));
  assert_eq!(handle.moves(), 1);
  // Released, they go for the next glyph.
  handle.release(&held);
  handle.tick();
  handle.tick();
  let after = key(letters.next().expect("a letter left"));
  land_keys(&mut handle, &fonts, &[after]);
  assert_eq!(handle.state(&fonts, 0, id('Q')), CellState::Absent);
  assert_eq!(handle.state(&fonts, 0, after.glyph), CellState::Ready);
  assert_eq!(handle.moves(), 2);
  // A glyph the worker could not make is missing.
  let t = id('Z');
  handle.mark_requested(0, &[t]);
  handle.land(0, CellsDone { owner: 0, cells: Vec::new(), failed: vec![t] });
  assert_eq!(handle.state(&fonts, 0, t), CellState::Missing);
  // Over replaced fonts, every glyph is stale.
  let replaced = handle_platform();
  assert_eq!(handle.state(&replaced.glyphs(), 0, after.glyph), CellState::Stale);
}

#[test]
fn a_full_glyph_is_retried_after_a_move_frees_room() {
  let platform = handle_platform();
  let fonts = platform.glyphs();
  let kind = CellKind::Mask { ppem: FULL_PPEM };
  let mut handle =
    FontHandle::new(&fonts, family_style("mono"), kind, Hint::Off, FallbackChain::None, FULL_MAX_SIDE).expect("handle");
  let face = fonts.face(MONO).expect("mono");
  let key = |c: char| GlyphKey { face: 0, glyph: face.glyph_id(c).expect("covered") };
  // Every cell held, one glyph a frame past the grace, until one is
  // refused: nothing could be evicted.
  let mut held = Vec::new();
  let mut letters = "ABCDEFGH".chars();
  let refused = loop {
    let next = key(letters.next().expect("the cap holds fewer than eight"));
    handle.hold(&[next]);
    handle.tick();
    handle.tick();
    land_keys(&mut handle, &fonts, &[next]);
    if handle.state(&fonts, 0, next.glyph) == CellState::Full {
      break next;
    }
    held.push(next);
  };
  handle.release(&[refused]);
  let moves = handle.moves();
  assert!(handle.settled(&[refused]), "a full glyph settles its request");
  assert!(handle.requests(&fonts, &[refused]).is_empty(), "full until the cells move");
  // Released, a new glyph lands by evicting them: a move, which frees room.
  handle.release(&held);
  handle.tick();
  handle.tick();
  land_keys(&mut handle, &fonts, &[key(letters.next().expect("a letter left"))]);
  assert!(handle.moves() > moves);
  assert_eq!(handle.state(&fonts, 0, refused.glyph), CellState::Absent, "retryable after the move");
  assert!(handle.settled(&[refused]), "a request already waiting on it still settles");
  assert_eq!(handle.requests(&fonts, &[refused]).len(), 1, "a request makes it again");
  handle.tick();
  handle.tick();
  land_keys(&mut handle, &fonts, &[refused]);
  assert_eq!(handle.state(&fonts, 0, refused.glyph), CellState::Ready);
}

// A face size whose capital cells are taller and wider than GROW_CAP.
const OVER_CAP_PPEM: f32 = 2000.0;

#[test]
fn a_handles_growth_that_still_does_not_fit_counts_a_move() {
  let platform = handle_platform();
  let fonts = platform.glyphs();
  let kind = CellKind::Mask { ppem: OVER_CAP_PPEM };
  let mut handle =
    FontHandle::new(&fonts, family_style("mono"), kind, Hint::Off, FallbackChain::None, GROW_CAP).expect("handle");
  let w = GlyphKey { face: 0, glyph: fonts.face(MONO).expect("mono").glyph_id('W').expect("covered") };
  assert_eq!(handle.size(), (512, 512));
  land_keys(&mut handle, &fonts, &[w]);
  // It grew to the cap on the way to refusing the cell: a move.
  assert_eq!(handle.state(&fonts, 0, w.glyph), CellState::Full);
  assert_eq!(handle.size(), (GROW_CAP, GROW_CAP));
  assert_eq!(handle.moves(), 1);
}

#[test]
fn a_handles_mask_cell_is_the_text_atlas_cell_at_phase_zero() {
  let platform = handle_platform();
  let fonts = platform.glyphs();
  // Bold and italic so the weight and slant reach the cell too.
  let run = RunStyle { font_style: FontStyle::Italic, ..family_style("sans") };
  let run = RunStyle { font_weight: FontWeight::Bold, ..run };
  let kind = CellKind::Mask { ppem: SIZE };
  let mut handle =
    FontHandle::new(&fonts, run, kind, Hint::Full, FallbackChain::None, HANDLE_MAX_SIDE).expect("handle");
  let face = fonts.face(SANS).expect("sans");
  let g = face.glyph_id('g').expect("g");
  let keys = handle.keys(&[0], &[g]).expect("keys");
  let requests = handle.requests(&fonts, &keys);
  let mut rasterizer = Rasterizer::default();
  let mine = rasterizer.rasterize(&requests[0].bytes, &requests[0].styles, &requests[0].request).expect("made");
  let key = StyleKey::new(SANS, SIZE, 700, 100.0, true, 0.0, Hint::Full);
  let text = text_cell_request(face, key, 0, vec![g]);
  let theirs = rasterizer.rasterize(face.bytes(), face.styles(), &text).expect("made");
  assert_eq!(mine.len(), 1);
  assert_eq!(mine, theirs);
}

#[test]
fn a_face_names_its_family_and_resolves_exactly() {
  let fonts = fonts(&[mono(), noto()]);
  assert_eq!(fonts.face(MONO).expect("mono").family(), "Noto Sans Mono");
  assert_eq!(fonts.resolve_exact("mono", &FaceQuery::REGULAR), Some(MONO));
  assert_eq!(fonts.resolve_exact("Noto Sans", &FaceQuery::REGULAR), Some(1));
  assert_eq!(fonts.resolve_exact("No Such Font", &FaceQuery::REGULAR), None, "no default, unlike resolve");
  assert_eq!(fonts.fallback_chain(MONO, &FaceQuery::REGULAR), vec![1]);
}
