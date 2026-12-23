// ore::video_codec: the output geometry a decoder's format keys describe
// and the planes it lends from a buffer (NV12 and planar, padded strides
// and slice heights, a crop, the padded height without crop keys, the
// failures), and, where the platform has no codec behind the facility,
// the absent backend and the plane that does not exist.

use std::collections::HashMap;

use crate::video_codec::{Chroma, Geometry, Planes, COLOR_I420, COLOR_NV12};

/// A colour format neither NV12 nor planar (a vendor's tiled layout).
const COLOR_VENDOR: i32 = 0x7fa3_0c03;

fn keys(pairs: &[(&str, i32)]) -> HashMap<String, i32> {
  pairs.iter().map(|&(k, v)| (k.to_string(), v)).collect()
}

fn geometry(pairs: &[(&str, i32)], configured: (u32, u32)) -> Result<Geometry, String> {
  let keys = keys(pairs);
  Geometry::from_keys(|key| keys.get(key).copied(), configured)
}

// A buffer whose every byte is its index, so a lent slice says where it
// starts.
fn buffer(len: usize) -> Vec<u8> {
  (0..len).map(|i| i as u8).collect()
}

// Where `inner` starts inside `outer`, in bytes.
fn start(outer: &[u8], inner: &[u8]) -> usize {
  inner.as_ptr() as usize - outer.as_ptr() as usize
}

fn interleaved<'a>(planes: &Planes<'a>) -> crate::video_codec::Plane<'a> {
  match planes.chroma {
    Chroma::Interleaved(uv) => uv,
    Chroma::Planar { .. } => panic!("expected interleaved chroma"),
  }
}

#[test]
fn nv12_with_a_padded_stride_and_slice_height_lends_every_row() {
  let g = geometry(&[("color-format", COLOR_NV12), ("stride", 8), ("slice-height", 6)], (4, 4)).expect("geometry");
  assert_eq!((g.width, g.height, g.stride, g.slice_height), (4, 4, 8, 6));
  // Luma: 3 strides and a row; chroma from 8 x 6, 1 stride and a row of 4.
  let buf = buffer(60);
  let planes = g.planes(&buf, 0).expect("planes");
  assert_eq!((planes.width, planes.height), (4, 4));
  assert_eq!((start(&buf, planes.y.data), planes.y.data.len(), planes.y.stride), (0, 28, 8));
  let uv = interleaved(&planes);
  assert_eq!((start(&buf, uv.data), uv.data.len(), uv.stride), (48, 12, 8));
}

#[test]
fn planar_chroma_has_half_the_stride_and_follows_the_padded_slices() {
  let g = geometry(&[("color-format", COLOR_I420), ("stride", 8), ("slice-height", 6)], (4, 4)).expect("geometry");
  let buf = buffer(66);
  let planes = g.planes(&buf, 0).expect("planes");
  let Chroma::Planar { u, v } = planes.chroma else { panic!("expected planar chroma") };
  // U after the luma's 8 x 6; V after U's 4 x 3.
  assert_eq!((start(&buf, u.data), u.data.len(), u.stride), (48, 6, 4));
  assert_eq!((start(&buf, v.data), v.data.len(), v.stride), (60, 6, 4));
}

#[test]
fn a_crop_sets_the_display_size_and_the_planes_origin() {
  let g = geometry(
    &[
      ("color-format", COLOR_NV12),
      ("width", 8),
      ("height", 8),
      ("crop-left", 2),
      ("crop-top", 2),
      ("crop-right", 5),
      ("crop-bottom", 5),
    ],
    (8, 8),
  )
  .expect("geometry");
  assert_eq!((g.width, g.height, g.stride, g.slice_height), (4, 4, 8, 8));
  let buf = buffer(96);
  let planes = g.planes(&buf, 0).expect("planes");
  assert_eq!((planes.width, planes.height), (4, 4));
  // Luma from row 2, column 2; chroma from chroma row 1, column 2.
  assert_eq!(start(&buf, planes.y.data), 2 * 8 + 2);
  assert_eq!(start(&buf, interleaved(&planes).data), 64 + 8 + 2);
}

#[test]
fn without_crop_keys_a_padded_height_shows_the_configured_size() {
  // A hardware decoder that pads 1080 to 1088 and says no crop.
  let (width, height, padded) = (1920, 1080, 1088);
  let g = geometry(
    &[("color-format", COLOR_NV12), ("width", width), ("height", padded), ("stride", width), ("slice-height", padded)],
    (width as u32, height as u32),
  )
  .expect("geometry");
  assert_eq!((g.width, g.height), (width as u32, height as u32));
  let buf = vec![0u8; (width * padded * 3 / 2) as usize];
  let planes = g.planes(&buf, 0).expect("planes");
  assert_eq!(planes.height, height as u32);
  assert_eq!(start(&buf, interleaved(&planes).data), (width * padded) as usize);
}

#[test]
fn the_offset_moves_every_plane() {
  let g = geometry(&[("color-format", COLOR_NV12)], (2, 2)).expect("geometry");
  let buf = buffer(16);
  let planes = g.planes(&buf, 10).expect("planes");
  assert_eq!(start(&buf, planes.y.data), 10);
  assert_eq!(start(&buf, interleaved(&planes).data), 14);
  assert!(g.planes(&buf, 17).is_err(), "an offset past the buffer");
}

#[test]
fn a_missing_colour_format_fails_the_geometry() {
  let e = geometry(&[("stride", 8)], (4, 4)).expect_err("no colour format");
  assert_eq!(e, "output format missing color-format");
}

#[test]
fn an_unknown_colour_format_fails_the_planes() {
  let g = geometry(&[("color-format", COLOR_VENDOR)], (4, 4)).expect("the geometry takes any colour format");
  let e = g.planes(&buffer(64), 0).expect_err("an unknown layout");
  assert!(e.starts_with("unsupported decoder color-format"), "{e}");
}

#[test]
fn a_buffer_one_byte_short_fails_the_planes() {
  let nv12 = geometry(&[("color-format", COLOR_NV12)], (4, 4)).expect("geometry");
  assert!(nv12.planes(&buffer(24), 0).is_ok());
  let e = nv12.planes(&buffer(23), 0).expect_err("one byte short");
  assert_eq!(e, "output buffer too small: 23 < 24");
  let i420 = geometry(&[("color-format", COLOR_I420)], (4, 4)).expect("geometry");
  assert!(i420.planes(&buffer(24), 0).is_ok());
  assert!(i420.planes(&buffer(23), 0).is_err());
}

#[cfg(not(target_os = "android"))]
mod absent {
  use crate::video_codec::{
    decoder_supported, encoder_supported, has_encoder, CodecErrorKind, DecodeTarget, Decoder, Encoder, EncoderConfig,
    RateControl, VideoCodec, ENCODER_FLUSH_TIMEOUT, ENCODER_STALL_TIMEOUT,
  };
  use crate::video_plane::{self, PlaneFit, VideoPlane};

  #[test]
  fn no_codec_is_behind_the_facility() {
    assert!(!decoder_supported());
    assert!(!encoder_supported());
    assert!(!has_encoder(VideoCodec::Vp9));
    assert!(!has_encoder(VideoCodec::Vp8));
  }

  #[test]
  fn every_constructor_answers_unsupported() {
    for codec in [VideoCodec::Vp8, VideoCodec::Vp9] {
      let Err(e) = Decoder::open(codec, 160, 120, DecodeTarget::Buffers) else { panic!("a decoder opened") };
      assert_eq!(e.kind, CodecErrorKind::Unsupported);
      let config = EncoderConfig {
        width: 160,
        height: 120,
        frame_rate: 30,
        bitrate_bps: 1_000_000,
        keyframe_interval_us: 2_000_000,
        rate_control: RateControl::Variable,
        stall_timeout: ENCODER_STALL_TIMEOUT,
        flush_timeout: ENCODER_FLUSH_TIMEOUT,
      };
      let Err(e) = Encoder::open(codec, &config) else { panic!("an encoder opened") };
      assert_eq!(e.kind, CodecErrorKind::Unsupported);
    }
  }

  // With no plane on the platform, no `DecodeTarget::Plane` can be built:
  // the plane's constructor errs.
  #[test]
  fn there_is_no_plane() {
    assert!(!video_plane::supported());
    assert!(VideoPlane::create(160, 120, PlaneFit::Contain).is_err());
    assert!(!video_plane::lost());
    assert_eq!(video_plane::vsync_ns(), None);
  }
}

// `Decoder` and `Encoder` are used on the thread that opened them: neither
// is `Send`, on every target. The check is the compiler's: if either type
// were `Send`, both impls below would apply to it and the call would be
// ambiguous, so this file would not build.
mod not_send {
  use crate::video_codec::{Decoder, Encoder};

  trait AmbiguousIfSend<A> {
    fn check() {}
  }
  impl<T: ?Sized> AmbiguousIfSend<()> for T {}
  impl<T: ?Sized + Send> AmbiguousIfSend<u8> for T {}

  #[test]
  fn decoder_and_encoder_are_not_send() {
    <Decoder as AmbiguousIfSend<_>>::check();
    <Encoder as AmbiguousIfSend<_>>::check();
  }
}
