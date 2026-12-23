// Encoding: the configuration, the packet, the contract every video encoder
// backend meets (the platform's encoder where ore has one, `ore::
// video_codec`, AMediaCodec on Android; libvpx where build.rs links it: see
// okf/done/video-encode.md), the codec choice and the "video-encode"
// availability fact it settles, and the RGBA to I420 conversion a source's
// frames take on the way in. The recorder (record.rs) drives one encoder
// per clip, on its own thread; nothing here knows a container. The one
// thread here is the platform encoder's availability probe.

use super::{PixelLayout, VideoCodec};

/// What the clip is for: the rate-control mode follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EncodeMode {
  /// A file: one-pass VBR, quality over a steady rate.
  Recording,
  /// A link: CBR and error-resilient frames, for a receiver that may lose
  /// a packet.
  Live,
}

#[derive(Clone, Debug)]
pub struct EncoderConfig {
  pub width: u32,
  pub height: u32,
  /// The nominal rate the rate control budgets for; frames carry their
  /// own timestamps.
  pub frame_rate: u32,
  pub bitrate_bps: u32,
  /// The longest run between keyframes (a seek lands on one, a joining
  /// viewer waits for one).
  pub keyframe_interval_us: i64,
  pub mode: EncodeMode,
  /// The codec, or None for the platform default: VP9 where this platform
  /// has an encoder for it, else VP8 (`default_codec`). A named codec the
  /// platform cannot encode is an error, never a fallback.
  pub codec: Option<VideoCodec>,
}

/// One coded frame: what a WebM SimpleBlock holds.
#[derive(Clone, Debug)]
pub struct EncodedFrame {
  pub pts_us: i64,
  pub keyframe: bool,
  pub data: Vec<u8>,
}

/// A synchronous video encoder: one tightly packed I420 frame in (the
/// `PixelLayout::I420` contract), zero or more packets out, `flush` at the
/// end for the remainder. The bitrate may change between frames. Used on
/// the thread that opened it (a platform codec is not `Send`).
pub trait VideoEncoder {
  fn encode(&mut self, i420: &[u8], pts_us: i64, force_keyframe: bool) -> Result<Vec<EncodedFrame>, String>;
  fn flush(&mut self) -> Result<Vec<EncodedFrame>, String>;
  fn set_bitrate(&mut self, bitrate_bps: u32) -> Result<(), String>;
}

/// Whether this platform has an encoder for `codec`: where ore has
/// platform encoders, whether one for `codec` is created by type (create
/// only, no configure); elsewhere whether libvpx is linked (it carries
/// both).
pub fn has_encoder(codec: VideoCodec) -> bool {
  if ore::video_codec::encoder_supported() {
    ore::video_codec::has_encoder(codec.into())
  } else {
    cfg!(vpx)
  }
}

/// The codec `record` takes when the app names none: the first of
/// `VideoCodec::PREFERRED` this platform has an encoder for. Err when it
/// has none.
pub fn default_codec() -> Result<VideoCodec, String> {
  VideoCodec::PREFERRED
    .iter()
    .copied()
    .find(|codec| has_encoder(*codec))
    .ok_or_else(|| "no video encoder on this device: neither VP9 nor VP8".to_string())
}

/// The platform's encoder for `config`, and the codec it encodes: the one
/// asked, or `default_codec()`. The platform's encoder where ore has them
/// (hardware where the device has one), libvpx otherwise. Corrects the
/// "video-encode" fact: an encoder that opens reports it available; a
/// platform with no encoder for any codec reports it unavailable. An asked
/// codec the platform lacks errs without touching the fact when another
/// codec exists.
pub fn open_encoder(config: &EncoderConfig) -> Result<(Box<dyn VideoEncoder>, VideoCodec), String> {
  let codec = match config.codec {
    Some(codec) => codec,
    None => match default_codec() {
      Ok(codec) => codec,
      Err(e) => {
        ore::video_codec::report_encoder(false);
        return Err(e);
      }
    },
  };
  match create_encoder(config, codec) {
    Ok(encoder) => {
      ore::video_codec::report_encoder(true);
      Ok((encoder, codec))
    }
    Err(e) => {
      if !VideoCodec::PREFERRED.iter().any(|c| has_encoder(*c)) {
        ore::video_codec::report_encoder(false);
      }
      Err(e)
    }
  }
}

fn create_encoder(config: &EncoderConfig, codec: VideoCodec) -> Result<Box<dyn VideoEncoder>, String> {
  if ore::video_codec::encoder_supported() {
    return Ok(Box::new(PlatformEncoder::open(config, codec)?));
  }
  software_encoder(config, codec)
}

#[cfg(vpx)]
fn software_encoder(config: &EncoderConfig, codec: VideoCodec) -> Result<Box<dyn VideoEncoder>, String> {
  Ok(Box::new(super::vpx::VpxEncoder::new(config, codec)?))
}

#[cfg(not(vpx))]
fn software_encoder(_config: &EncoderConfig, codec: VideoCodec) -> Result<Box<dyn VideoEncoder>, String> {
  Err(format!("no {} encoder on this platform (no platform encoder, no libvpx)", codec.name()))
}

/// The platform's encoder (`ore::video_codec::Encoder`) under the
/// `VideoEncoder` contract: the mode as ore's rate control, ore's default
/// stall and flush bounds, and each lent packet copied into an
/// `EncodedFrame`.
struct PlatformEncoder(ore::video_codec::Encoder);

impl PlatformEncoder {
  fn open(config: &EncoderConfig, codec: VideoCodec) -> Result<PlatformEncoder, String> {
    let config = ore::video_codec::EncoderConfig {
      width: config.width,
      height: config.height,
      frame_rate: config.frame_rate,
      bitrate_bps: config.bitrate_bps,
      keyframe_interval_us: config.keyframe_interval_us,
      rate_control: match config.mode {
        EncodeMode::Recording => ore::video_codec::RateControl::Variable,
        EncodeMode::Live => ore::video_codec::RateControl::Constant,
      },
      stall_timeout: ore::video_codec::ENCODER_STALL_TIMEOUT,
      flush_timeout: ore::video_codec::ENCODER_FLUSH_TIMEOUT,
    };
    ore::video_codec::Encoder::open(codec.into(), &config).map(PlatformEncoder).map_err(|e| e.message)
  }
}

fn encoded(packet: ore::video_codec::Packet<'_>) -> EncodedFrame {
  EncodedFrame { pts_us: packet.pts_us, keyframe: packet.keyframe, data: packet.data.to_vec() }
}

impl VideoEncoder for PlatformEncoder {
  fn encode(&mut self, i420: &[u8], pts_us: i64, force_keyframe: bool) -> Result<Vec<EncodedFrame>, String> {
    let mut out = Vec::new();
    self.0.encode(i420, pts_us, force_keyframe, |packet| out.push(encoded(packet))).map_err(|e| e.message)?;
    Ok(out)
  }

  fn flush(&mut self) -> Result<Vec<EncodedFrame>, String> {
    let mut out = Vec::new();
    self.0.flush(|packet| out.push(encoded(packet))).map_err(|e| e.message)?;
    Ok(out)
  }

  fn set_bitrate(&mut self, bitrate_bps: u32) -> Result<(), String> {
    self.0.set_bitrate(bitrate_bps).map_err(|e| e.message)
  }
}

/// Settle the "video-encode" fact without recording: where ore has no
/// platform encoders, at once (available when libvpx is linked); where it
/// has, on a short thread of its own, once per process, that creates an
/// encoder by type (VP9, then VP8; create only) and reports what it found.
/// Called when `flux:video` loads, never at engine init, so an app that
/// does not record pays nothing.
pub fn probe_availability() {
  if !ore::video_codec::encoder_supported() {
    ore::video_codec::report_encoder(cfg!(vpx));
    return;
  }
  static PROBED: std::sync::Once = std::sync::Once::new();
  PROBED.call_once(|| {
    let spawned = std::thread::Builder::new()
      .name("sol-video-encode-probe".to_string())
      .spawn(|| ore::video_codec::report_encoder(default_codec().is_ok()));
    if let Err(e) = spawned {
      log::warn!("[forge::video] video-encode probe did not start: {e}");
    }
  });
}

// BT.601 studio-range RGB to YCbCr, fixed point with eight fractional bits
// (the ITU coefficients times 256, rounded): Y in 16..235, chroma in
// 16..240 around 128. The matrix the track's Colour element names, so a
// player converts back with the same one.
const Y_R: i32 = 66;
const Y_G: i32 = 129;
const Y_B: i32 = 25;
const U_R: i32 = -38;
const U_G: i32 = -74;
const U_B: i32 = 112;
const V_R: i32 = 112;
const V_G: i32 = -94;
const V_B: i32 = -18;
const Y_OFFSET: i32 = 16;
const CHROMA_OFFSET: i32 = 128;
const FIXED_SHIFT: u32 = 8;
const FIXED_HALF: i32 = 1 << (FIXED_SHIFT - 1);
const RGBA_BYTES: usize = 4;

/// Convert a tightly packed RGBA8 frame (the camera tap's and the window
/// tap's layout) into tightly packed I420 in `out`, replacing its
/// contents. Chroma is the mean of each 2x2 block; an odd edge repeats its
/// last row or column. Errs when `rgba` is not `width` x `height` pixels.
pub fn rgba_to_i420(rgba: &[u8], width: u32, height: u32, out: &mut Vec<u8>) -> Result<(), String> {
  let (w, h) = (width as usize, height as usize);
  if rgba.len() != w * h * RGBA_BYTES {
    return Err(format!("frame of {} bytes is not {width}x{height} RGBA", rgba.len()));
  }
  let (cw, ch) = (width.div_ceil(2) as usize, height.div_ceil(2) as usize);
  out.clear();
  out.resize(PixelLayout::I420.frame_size(width, height), 0);
  let (y_plane, chroma) = out.split_at_mut(w * h);
  let (u_plane, v_plane) = chroma.split_at_mut(cw * ch);

  for (row, y_row) in y_plane.chunks_exact_mut(w.max(1)).enumerate() {
    let src = &rgba[row * w * RGBA_BYTES..(row + 1) * w * RGBA_BYTES];
    for (px, y) in src.chunks_exact(RGBA_BYTES).zip(y_row.iter_mut()) {
      let (r, g, b) = (px[0] as i32, px[1] as i32, px[2] as i32);
      *y = (((Y_R * r + Y_G * g + Y_B * b + FIXED_HALF) >> FIXED_SHIFT) + Y_OFFSET) as u8;
    }
  }
  for cy in 0..ch {
    let rows = [2 * cy, (2 * cy + 1).min(h - 1)];
    for cx in 0..cw {
      let cols = [2 * cx, (2 * cx + 1).min(w - 1)];
      let (mut u, mut v) = (0i32, 0i32);
      for row in rows {
        for col in cols {
          let at = (row * w + col) * RGBA_BYTES;
          let (r, g, b) = (rgba[at] as i32, rgba[at + 1] as i32, rgba[at + 2] as i32);
          u += U_R * r + U_G * g + U_B * b;
          v += V_R * r + V_G * g + V_B * b;
        }
      }
      // Four samples: the mean before the fixed-point shift keeps the
      // rounding to one step.
      u_plane[cy * cw + cx] = (((u / 4 + FIXED_HALF) >> FIXED_SHIFT) + CHROMA_OFFSET) as u8;
      v_plane[cy * cw + cx] = (((v / 4 + FIXED_HALF) >> FIXED_SHIFT) + CHROMA_OFFSET) as u8;
    }
  }
  Ok(())
}
