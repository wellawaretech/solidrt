use crate::window::{edid_panel, points_per_mm, px_per_mm, px_per_mm_from_dpi, EdidPanel};

const EPSILON: f32 = 1e-4;

/// A phone panel of 400 dpi at a display scale of 2.5: 400 / 25.4 pixels
/// per mm, 2.5 pixels per point.
#[test]
fn dpi_at_a_scale_becomes_points_per_mm() {
  const DPI: f32 = 400.0;
  const SCALE: f32 = 2.5;
  let density = points_per_mm(px_per_mm_from_dpi((DPI, DPI)), SCALE).expect("a plausible density");
  assert!((density - DPI / 25.4 / SCALE).abs() < EPSILON, "{density}");
}

/// x and y differ by a rounding in the reported size: the mean.
#[test]
fn the_density_is_the_mean_of_x_and_y() {
  let density = points_per_mm((4.0, 4.2), 1.0).expect("a plausible density");
  assert!((density - 4.1).abs() < EPSILON, "{density}");
}

/// A zero, an aspect ratio in the size fields (16 by 9 "mm" for a
/// 1600 by 900 panel: 100 pixels per mm), a size in centimetres, and x and
/// y that disagree are no measurement.
#[test]
fn an_implausible_density_is_none() {
  assert_eq!(points_per_mm((0.0, 0.0), 1.0), None);
  assert_eq!(points_per_mm(px_per_mm((1600.0, 900.0), (16.0, 9.0)).expect("a nonzero size"), 1.0), None);
  assert_eq!(points_per_mm(px_per_mm((1600.0, 900.0), (35.0, 20.0)).expect("a nonzero size"), 1.0), None);
  assert_eq!(points_per_mm((4.0, 8.0), 1.0), None);
  assert_eq!(points_per_mm((f32::NAN, 4.0), 1.0), None);
  assert_eq!(points_per_mm((4.0, 4.0), 0.0), None);
}

/// A monitor turned to portrait reports its pixels turned and its size as
/// built: the size is turned to match.
#[test]
fn a_rotated_display_matches_its_size_to_its_pixels() {
  let (x, y) = px_per_mm((900.0, 1600.0), (400.0, 225.0)).expect("a nonzero size");
  assert!((x - 4.0).abs() < EPSILON && (y - 4.0).abs() < EPSILON, "{x} {y}");
  assert_eq!(px_per_mm((1600.0, 900.0), (0.0, 225.0)), None);
}

// A 128-byte EDID base block with the header, the base block's own size
// in whole centimetres, the given first descriptor and a valid checksum.
fn edid(size_cm: (u8, u8), first_descriptor: [u8; 18]) -> Vec<u8> {
  let mut block = vec![0u8; 128];
  block[..8].copy_from_slice(&[0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00]);
  block[21] = size_cm.0;
  block[22] = size_cm.1;
  block[54..72].copy_from_slice(&first_descriptor);
  let sum = block[..127].iter().fold(0u8, |s, b| s.wrapping_add(*b));
  block[127] = 0u8.wrapping_sub(sum);
  block
}

// A detailed timing descriptor with a nonzero pixel clock, the given
// active pixels (low 8 bits each, the high 4 bits in the upper nibble of
// bytes 4 and 7) and image size (low 8 bits each, then the high 4 bits of
// each in one byte).
fn timing(pixels: (u32, u32), mm: (u32, u32)) -> [u8; 18] {
  let mut d = [0u8; 18];
  d[0] = 0x01;
  d[2] = (pixels.0 & 0xFF) as u8;
  d[4] = (((pixels.0 >> 8) & 0x0F) << 4) as u8;
  d[5] = (pixels.1 & 0xFF) as u8;
  d[7] = (((pixels.1 >> 8) & 0x0F) << 4) as u8;
  d[12] = (mm.0 & 0xFF) as u8;
  d[13] = (mm.1 & 0xFF) as u8;
  d[14] = (((mm.0 >> 8) & 0x0F) << 4 | ((mm.1 >> 8) & 0x0F)) as u8;
  d
}

const PIXELS: (u32, u32) = (2400, 1350);

/// The preferred timing's image size and active pixels, high bits
/// included, checked against the base block's centimetres.
#[test]
fn edid_panel_comes_from_the_preferred_timing() {
  let panel = edid_panel(&edid((70, 40), timing(PIXELS, (700, 395)))).expect("a usable timing");
  assert_eq!(panel, EdidPanel { size_mm: (700.0, 395.0), pixels: PIXELS });
  let small = edid_panel(&edid((15, 9), timing((1200, 720), (150, 90)))).expect("a usable timing");
  assert_eq!(small, EdidPanel { size_mm: (150.0, 90.0), pixels: (1200, 720) });
}

/// A timing whose size is in centimetres, on a panel below 100 dpi where
/// the range check lets it through, disagrees with the base block's
/// centimetres; without them (zero, or an aspect ratio in one byte) the
/// timing's size stands.
#[test]
fn edid_size_in_centimetres_is_caught_by_the_base_block() {
  assert_eq!(edid_panel(&edid((52, 32), timing((1920, 1200), (52, 32)))), None);
  let unchecked = edid_panel(&edid((0, 0), timing(PIXELS, (700, 395)))).expect("a usable timing");
  assert_eq!(unchecked.size_mm, (700.0, 395.0));
  let aspect = edid_panel(&edid((79, 0), timing(PIXELS, (700, 395)))).expect("a usable timing");
  assert_eq!(aspect.size_mm, (700.0, 395.0));
}

/// No header, a bad checksum, a display descriptor first, a zero size or
/// zero pixels, a short read: no panel.
#[test]
fn edid_without_a_usable_timing_is_none() {
  let good = || edid((70, 40), timing(PIXELS, (700, 395)));
  let mut headless = good();
  headless[0] = 0x01;
  assert_eq!(edid_panel(&headless), None);
  let mut corrupt = good();
  corrupt[60] ^= 0x01;
  assert_eq!(edid_panel(&corrupt), None);
  assert_eq!(edid_panel(&edid((70, 40), [0u8; 18])), None);
  assert_eq!(edid_panel(&edid((0, 0), timing(PIXELS, (0, 395)))), None);
  assert_eq!(edid_panel(&edid((0, 0), timing((0, 1350), (700, 395)))), None);
  assert_eq!(edid_panel(&good()[..100]), None);
}
