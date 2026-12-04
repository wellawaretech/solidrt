use crate::camera::prompts_for_driver;

// The Linux backends never prompt, so a long Pending there is a wedge.
#[test]
fn linux_backends_show_no_prompt() {
  assert!(!prompts_for_driver(Some("v4l2")));
  assert!(!prompts_for_driver(Some("pipewire")));
}

// The OS backends with a permission dialog may be waiting on the user.
#[test]
fn os_backends_may_prompt() {
  assert!(prompts_for_driver(Some("android")));
  assert!(prompts_for_driver(Some("coremedia")));
  assert!(prompts_for_driver(Some("mediafoundation")));
}

// No driver yet (the subsystem not up) leans toward a prompt: no deadline
// rather than a wrong one.
#[test]
fn no_driver_may_prompt() {
  assert!(prompts_for_driver(None));
}

// A frame as SDL's Android backend hands a V-first YUV_420_888 camera
// buffer: NV12, a row pitch wider than the width, neutral chroma except the
// last V of each chroma row, which the shifted copy read from the padding.
mod chroma_column {
  use sdl3::sys::pixels::SDL_PIXELFORMAT_NV12;

  use crate::camera::{convert_to_rgba, mend_last_chroma_column};

  /// Frame width in pixels (even, as the camera delivers it).
  const WIDTH: usize = 64;
  /// Frame height in pixels.
  const HEIGHT: usize = 16;
  /// Row padding past the width, in bytes.
  const PAD: usize = 32;
  const PITCH: usize = WIDTH + PAD;
  /// Mid-grey luma at the top row.
  const LUMA_BASE: u8 = 128;
  /// Luma step per row, so rows differ from each other.
  const LUMA_STEP: u8 = 4;
  /// Neutral chroma (no colour).
  const NEUTRAL: u8 = 128;
  /// What the shifted copy reads from the row padding.
  const PADDING: u8 = 0;
  const RGBA_BYTES: usize = 4;

  fn chroma_rows() -> usize {
    HEIGHT.div_ceil(2)
  }

  // The NV12 frame with the misread last V in every chroma row.
  fn faulty_frame() -> Vec<u8> {
    let mut frame = vec![PADDING; PITCH * (HEIGHT + chroma_rows())];
    for row in 0..HEIGHT {
      let luma = LUMA_BASE + LUMA_STEP * row as u8;
      frame[row * PITCH..row * PITCH + WIDTH].fill(luma);
    }
    for row in 0..chroma_rows() {
      let start = PITCH * (HEIGHT + row);
      frame[start..start + WIDTH].fill(NEUTRAL);
      frame[start + WIDTH - 1] = PADDING;
    }
    frame
  }

  fn convert(frame: &[u8]) -> Vec<u8> {
    let mut rgba = Vec::new();
    // SAFETY: `frame` holds a whole NV12 image of WIDTH by HEIGHT with
    // PITCH bytes per row, live for the call.
    let row_bytes = unsafe {
      convert_to_rgba(WIDTH, HEIGHT, SDL_PIXELFORMAT_NV12, frame.as_ptr() as *const std::ffi::c_void, PITCH, &mut rgba)
    }
    .expect("NV12 converts to RGBA");
    assert_eq!(row_bytes, WIDTH * RGBA_BYTES);
    rgba
  }

  fn pixel(rgba: &[u8], row: usize, column: usize) -> &[u8] {
    let at = (row * WIDTH + column) * RGBA_BYTES;
    &rgba[at..at + RGBA_BYTES]
  }

  // Without the mend the last chroma pair's two columns differ from the
  // pair before: the test reproduces the fault.
  #[test]
  fn misread_chroma_colours_the_last_columns() {
    let rgba = convert(&faulty_frame());
    for row in 0..HEIGHT {
      assert_ne!(pixel(&rgba, row, WIDTH - 1), pixel(&rgba, row, WIDTH - 3), "row {row}");
    }
  }

  // With the mend the last two columns match the columns before them.
  #[test]
  fn mended_chroma_matches_the_neighbour_columns() {
    let mut frame = faulty_frame();
    mend_last_chroma_column(&mut frame[PITCH * HEIGHT..], WIDTH, PITCH, chroma_rows());
    let rgba = convert(&frame);
    for row in 0..HEIGHT {
      assert_eq!(pixel(&rgba, row, WIDTH - 1), pixel(&rgba, row, WIDTH - 2), "row {row}");
      assert_eq!(pixel(&rgba, row, WIDTH - 2), pixel(&rgba, row, WIDTH - 3), "row {row}");
    }
  }

  /// A small chroma plane's row pitch, in bytes.
  const SMALL_PITCH: usize = 8;
  /// A small chroma plane's row count.
  const SMALL_ROWS: usize = 3;
  /// The V the pair before the last one carries.
  const PREVIOUS_V: u8 = 90;
  /// A U sample, which the mend never touches.
  const SOME_U: u8 = 60;
  /// A byte the mend must leave alone.
  const UNTOUCHED: u8 = 7;
  /// An even width of three chroma pairs: U,V at bytes 0..6, last V at 5.
  const EVEN_WIDTH: usize = 6;
  /// An odd width, rounded up to three pairs: last V at 5.
  const ODD_WIDTH: usize = 5;
  /// A width of one chroma pair, with no previous V to copy.
  const ONE_PAIR_WIDTH: usize = 2;
  /// The length of a short last row, which ends before its last V.
  const SHORT_ROW: usize = 4;

  // Every row's last V, the last row's included, takes the previous V;
  // U and padding stay.
  #[test]
  fn mend_copies_the_previous_v_in_every_row() {
    let width = EVEN_WIDTH;
    let mut chroma = vec![UNTOUCHED; SMALL_PITCH * SMALL_ROWS];
    for row in chroma.chunks_mut(SMALL_PITCH) {
      row[2] = SOME_U;
      row[3] = PREVIOUS_V;
      row[4] = SOME_U;
      row[5] = PADDING;
    }
    mend_last_chroma_column(&mut chroma, width, SMALL_PITCH, SMALL_ROWS);
    for row in chroma.chunks(SMALL_PITCH) {
      assert_eq!(row[5], PREVIOUS_V);
      assert_eq!(row[4], SOME_U);
      assert_eq!(&row[6..], &[UNTOUCHED; SMALL_PITCH - EVEN_WIDTH]);
    }
  }

  // An odd width rounds up to a whole last pair: its V sits at byte
  // 2 * ((width + 1) / 2) - 1.
  #[test]
  fn mend_handles_an_odd_width() {
    let width = ODD_WIDTH;
    let mut chroma = vec![UNTOUCHED; SMALL_PITCH];
    chroma[3] = PREVIOUS_V;
    chroma[5] = PADDING;
    mend_last_chroma_column(&mut chroma, width, SMALL_PITCH, 1);
    assert_eq!(chroma[5], PREVIOUS_V);
    assert_eq!(chroma[4], UNTOUCHED);
  }

  // A row with one chroma pair has no previous V, and a short last row
  // that ends before its last V is left alone.
  #[test]
  fn mend_leaves_too_small_rows_alone() {
    let mut one_pair = vec![UNTOUCHED; SMALL_PITCH];
    mend_last_chroma_column(&mut one_pair, ONE_PAIR_WIDTH, SMALL_PITCH, 1);
    assert_eq!(one_pair, vec![UNTOUCHED; SMALL_PITCH]);

    let width = EVEN_WIDTH;
    let mut short = vec![UNTOUCHED; SMALL_PITCH + SHORT_ROW];
    short[3] = PREVIOUS_V;
    short[SMALL_PITCH + 3] = PREVIOUS_V;
    mend_last_chroma_column(&mut short, width, SMALL_PITCH, 2);
    assert_eq!(short[5], PREVIOUS_V);
    assert_eq!(&short[SMALL_PITCH..], &[UNTOUCHED, UNTOUCHED, UNTOUCHED, PREVIOUS_V]);
  }
}
