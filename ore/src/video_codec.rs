//! The platform's video codecs: a VP8 or VP9 decoder that lends its
//! decoded pictures (or gives them to the video plane), and an encoder that
//! takes packed I420 and lends its packets. One contract on every target;
//! the backend is the OS's codec API, MediaCodec on Android
//! (`video_codec/android.rs`). Where the platform has none behind this
//! facility, `decoder_supported` and `encoder_supported` are false and
//! every constructor answers `Unsupported`.
//!
//! ore owns no thread and no queue here: every call is a poll on the
//! caller's thread, with its wait as an argument or bounded by a named
//! default with a knob. `Decoder` and `Encoder` are not `Send`: they are
//! used on the thread that opened them. An `Output` borrows its decoder, so
//! it cannot outlive the codec, and an output dropped unreleased goes back
//! to the codec unshown. An `Input` cannot go back: take one only with the
//! data in hand.
//!
//! The "video-encode" availability fact (`encoder_availability`) is set by
//! whoever opens encoders (`report_encoder`): forge, when `flux:video`
//! loads and at every `record()`.

#[cfg(not(target_os = "android"))]
mod absent;
#[cfg(target_os = "android")]
mod android;

#[cfg(not(target_os = "android"))]
use absent as backend;
#[cfg(target_os = "android")]
use android as backend;

use std::fmt;
use std::marker::PhantomData;
use std::rc::Rc;
use std::time::Duration;

use crate::availability::{self, Availability, Facility};
use crate::video_plane::VideoPlane;

/// The coded format of a stream: the two VP codecs, both royalty-free.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VideoCodec {
  Vp8,
  Vp9,
}

/// What kind of failure a codec call met.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodecErrorKind {
  /// No codec facility on this platform, or no codec of the kind asked.
  Unsupported,
  /// The codec exists and the call failed.
  Failed,
}

/// A codec call's failure: its kind and the message for the log and the
/// app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodecError {
  pub kind: CodecErrorKind,
  pub message: String,
}

impl CodecError {
  pub(crate) fn unsupported(message: impl Into<String>) -> CodecError {
    CodecError { kind: CodecErrorKind::Unsupported, message: message.into() }
  }

  // The backends' failures; the absent one has only `unsupported`.
  #[cfg_attr(not(target_os = "android"), allow(dead_code))]
  pub(crate) fn failed(message: impl Into<String>) -> CodecError {
    CodecError { kind: CodecErrorKind::Failed, message: message.into() }
  }
}

impl fmt::Display for CodecError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(&self.message)
  }
}

impl std::error::Error for CodecError {}

/// Whether this platform has decoders behind this facility.
pub fn decoder_supported() -> bool {
  backend::decoder_supported()
}

/// Whether this platform has encoders behind this facility.
pub fn encoder_supported() -> bool {
  backend::encoder_supported()
}

/// Whether an encoder for `codec` can be created (create only, no
/// configure). May take tens of milliseconds: not for a UI thread.
pub fn has_encoder(codec: VideoCodec) -> bool {
  backend::has_encoder(codec)
}

/// The "video-encode" fact now: whether this device has an encoder a
/// recording can open (VP9 or VP8, either). `Unknown` until a probe or an
/// open reported it (`report_encoder`).
pub fn encoder_availability() -> Availability {
  availability::of(Facility::VideoEncode)
}

/// Record what a probe or an encoder open found: an encoder (`Available`)
/// or none (`Unavailable`). Any thread.
pub fn report_encoder(found: bool) {
  availability::set(Facility::VideoEncode, if found { Availability::Available } else { Availability::Unavailable })
}

// Not Send, not Sync: a codec is used on the thread that opened it.
type ThreadBound = PhantomData<*const ()>;

/// Where a decoder's pictures go.
pub enum DecodeTarget {
  /// Pictures are read through `Output::planes`.
  Buffers,
  /// Pictures go to the plane through `Output::release_at`. The decoder
  /// holds the plane until its codec is gone, so the codec has released
  /// the plane's surface before the plane's view is removed.
  Plane(Rc<VideoPlane>),
}

/// A decoder for one stream. Not Send: used on the thread that opened it.
pub struct Decoder {
  inner: backend::Decoder,
  _thread: ThreadBound,
}

impl Decoder {
  /// Open a `codec` decoder for a `width` x `height` stream: one attempt.
  /// `Unsupported` without a decoder for `codec`; `Failed` when it does not
  /// configure or start (hardware instances are limited: a caller switching
  /// streams may retry).
  pub fn open(codec: VideoCodec, width: u32, height: u32, target: DecodeTarget) -> Result<Decoder, CodecError> {
    Ok(Decoder { inner: backend::Decoder::open(codec, width, height, target)?, _thread: PhantomData })
  }

  /// A free input slot within `wait`; None when the codec holds all it can.
  /// A slot dropped unqueued is lost until `flush`: take one only with data
  /// in hand.
  pub fn input(&self, wait: Duration) -> Result<Option<Input<'_>>, CodecError> {
    Ok(self.inner.input(wait)?.map(|inner| Input { inner }))
  }

  /// The next output within `wait`; None when none is ready. A format
  /// change is absorbed: with `DecodeTarget::Buffers` the call reads the
  /// new geometry and waits on; on a plane it ends the call with None. A
  /// geometry that cannot be read fails the call.
  pub fn output(&self, wait: Duration) -> Result<Option<Output<'_>>, CodecError> {
    Ok(self.inner.output(wait)?.map(|inner| Output { inner }))
  }

  /// Forget everything queued or in flight (a seek). An output still held
  /// is void after it: the codec owns its buffer again, so dropping it
  /// gives nothing back, and reading, releasing or discarding it errs.
  pub fn flush(&self) -> Result<(), CodecError> {
    self.inner.flush()
  }
}

/// A free input slot, the codec's until queued.
pub struct Input<'d> {
  inner: backend::Input<'d>,
}

impl Input<'_> {
  /// The most bytes `queue` takes.
  pub fn capacity(&self) -> usize {
    self.inner.capacity()
  }

  /// Copy `data` in and queue it with its presentation time. `Failed` when
  /// it exceeds `capacity` (the slot is lost until `flush`).
  pub fn queue(self, data: &[u8], pts_us: i64) -> Result<(), CodecError> {
    self.inner.queue(data, pts_us)
  }

  /// Queue the end of the stream.
  pub fn end(self) -> Result<(), CodecError> {
    self.inner.end()
  }
}

/// One output, the codec's until released. Dropped unreleased, it goes
/// back unshown; a `Decoder::flush` since it came out voids it.
pub struct Output<'d> {
  inner: backend::Output<'d>,
}

impl Output<'_> {
  pub fn pts_us(&self) -> i64 {
    self.inner.pts_us()
  }

  /// The stream's last output (the end-of-stream flag came out with it).
  pub fn end_of_stream(&self) -> bool {
    self.inner.end_of_stream()
  }

  /// Whether the output carries a picture: false for a bare end-of-stream
  /// marker.
  pub fn has_picture(&self) -> bool {
    self.inner.has_picture()
  }

  /// The picture, lent from the codec's buffer (`DecodeTarget::Buffers`).
  /// `Failed` when the buffer does not hold the picture its geometry
  /// describes, the picture went to a plane, or a flush voided the output.
  pub fn planes(&self) -> Result<Planes<'_>, CodecError> {
    self.inner.planes()
  }

  /// Show the picture on the plane at `at_ns` on `time::monotonic_ns`.
  pub fn release_at(self, at_ns: i64) -> Result<(), CodecError> {
    self.inner.release_at(at_ns)
  }

  /// Give the output back unshown.
  pub fn discard(self) -> Result<(), CodecError> {
    self.inner.discard()
  }
}

/// A 4:2:0 picture at display size. Row `r` of a plane is
/// `data[r * stride..][..row_bytes]`; `data` holds every row. The row bytes
/// are `width` for luma, the chroma width (`width` halved, rounded up)
/// per chroma plane, twice that for interleaved chroma.
#[derive(Clone, Copy, Debug)]
pub struct Planes<'a> {
  pub width: u32,
  pub height: u32,
  pub y: Plane<'a>,
  pub chroma: Chroma<'a>,
}

/// One plane's rows: `stride` bytes apart, the first at the start.
#[derive(Clone, Copy, Debug)]
pub struct Plane<'a> {
  pub data: &'a [u8],
  pub stride: usize,
}

/// The chroma of a 4:2:0 picture.
#[derive(Clone, Copy, Debug)]
pub enum Chroma<'a> {
  /// One plane of U, V pairs (NV12).
  Interleaved(Plane<'a>),
  /// A U plane and a V plane (I420).
  Planar { u: Plane<'a>, v: Plane<'a> },
}

/// What an encoder's rate control holds steady.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RateControl {
  /// Quality over a steady rate (a file).
  Variable,
  /// A steady rate (a link).
  Constant,
}

/// How long `Encoder::encode` waits by default for the codec to take a
/// frame before it errs as stalled: far beyond any frame interval.
pub const ENCODER_STALL_TIMEOUT: Duration = Duration::from_millis(1000);
/// How long `Encoder::flush` waits by default for the end of the stream:
/// time for a codec to finish what it holds.
pub const ENCODER_FLUSH_TIMEOUT: Duration = Duration::from_millis(2000);

/// An encoder's configuration.
#[derive(Clone, Debug)]
pub struct EncoderConfig {
  pub width: u32,
  pub height: u32,
  /// The nominal rate the rate control budgets for; frames carry their own
  /// timestamps.
  pub frame_rate: u32,
  pub bitrate_bps: u32,
  /// The longest run between keyframes.
  pub keyframe_interval_us: i64,
  pub rate_control: RateControl,
  /// How long `encode` waits for the codec to take a frame
  /// (`ENCODER_STALL_TIMEOUT` by default). The wait goes in steps of the
  /// backend's (50 ms on Android), so the bound rounds up to whole steps,
  /// at least one.
  pub stall_timeout: Duration,
  /// How long `flush` waits for the end of the stream
  /// (`ENCODER_FLUSH_TIMEOUT` by default), in steps of the backend's (100 ms
  /// on Android): the bound rounds up to whole steps, at least one.
  pub flush_timeout: Duration,
}

/// One coded frame, lent from the codec's buffer for the call.
#[derive(Clone, Copy, Debug)]
pub struct Packet<'a> {
  pub pts_us: i64,
  pub keyframe: bool,
  pub data: &'a [u8],
}

/// An encoder for one stream. Not Send: used on the thread that opened it.
pub struct Encoder {
  inner: backend::Encoder,
  _thread: ThreadBound,
}

impl Encoder {
  /// Open a `codec` encoder for `config`. `Unsupported` without an encoder
  /// for `codec`; `Failed` when it takes no input format this facility
  /// fills, or does not start.
  pub fn open(codec: VideoCodec, config: &EncoderConfig) -> Result<Encoder, CodecError> {
    Ok(Encoder { inner: backend::Encoder::open(codec, config)?, _thread: PhantomData })
  }

  /// One tightly packed I420 frame of the configured size in; every packet
  /// that is ready out, through `out`. A codec is asynchronous inside: a
  /// frame queued now comes out a few calls later. Errs when the codec
  /// takes no frame within the configured `stall_timeout` (rounded up to
  /// the backend's step), and after `flush`.
  pub fn encode(
    &mut self,
    i420: &[u8],
    pts_us: i64,
    force_keyframe: bool,
    mut out: impl FnMut(Packet<'_>),
  ) -> Result<(), CodecError> {
    self.inner.encode(i420, pts_us, force_keyframe, &mut out)
  }

  /// Signal the end and drain what the codec holds through `out`, within
  /// the configured `flush_timeout` (rounded up to the backend's step; past
  /// it the stream ends with what came out, and a warning is logged). Once:
  /// a second call does nothing.
  pub fn flush(&mut self, mut out: impl FnMut(Packet<'_>)) -> Result<(), CodecError> {
    self.inner.flush(&mut out)
  }

  /// Change the target bitrate between frames.
  pub fn set_bitrate(&mut self, bitrate_bps: u32) -> Result<(), CodecError> {
    self.inner.set_bitrate(bitrate_bps)
  }
}

// MediaCodecInfo.CodecCapabilities colour formats (Java-level constants, no
// ndk-sys symbols): 21 = YUV420SemiPlanar (NV12), 19 = YUV420Planar (I420).
#[cfg(any(target_os = "android", test))]
pub(crate) const COLOR_NV12: i32 = 21;
#[cfg(any(target_os = "android", test))]
pub(crate) const COLOR_I420: i32 = 19;

/// Where a decoder's output buffer holds the picture: the output format's
/// colour format, stride, slice height and crop, read at the format-changed
/// event (or on demand, for a codec that skips it). Crop keys are read as
/// plain i32s: `rect` is gated to API 28 and the floor is 26.
#[cfg(any(target_os = "android", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Geometry {
  pub(crate) color_format: i32,
  pub(crate) stride: usize,
  pub(crate) slice_height: usize,
  pub(crate) crop_left: usize,
  pub(crate) crop_top: usize,
  /// The display size.
  pub(crate) width: u32,
  pub(crate) height: u32,
}

#[cfg(any(target_os = "android", test))]
impl Geometry {
  /// The geometry the output format's keys describe (`get` reads one
  /// key), for a stream configured at `configured` (width, height). The
  /// colour format is required; stride and slice height fall back to the
  /// coded size, the crop origin to 0.
  pub(crate) fn from_keys(get: impl Fn(&str) -> Option<i32>, configured: (u32, u32)) -> Result<Geometry, String> {
    let color_format = get("color-format").ok_or("output format missing color-format")?;
    let coded_w = get("width").unwrap_or(configured.0 as i32);
    let coded_h = get("height").unwrap_or(configured.1 as i32);
    let stride = get("stride").filter(|&v| v > 0).unwrap_or(coded_w) as usize;
    let slice_height = get("slice-height").filter(|&v| v > 0).unwrap_or(coded_h) as usize;
    let crop_left = get("crop-left").unwrap_or(0).max(0) as usize;
    let crop_top = get("crop-top").unwrap_or(0).max(0) as usize;
    // Display size: the crop when present, the configured stream size
    // otherwise (the probed TV emits no crop keys and pads height to 1088;
    // the container's size is the display truth there).
    let (width, height) = match (get("crop-right"), get("crop-bottom")) {
      (Some(right), Some(bottom)) => {
        ((right - crop_left as i32 + 1).max(0) as u32, (bottom - crop_top as i32 + 1).max(0) as u32)
      }
      _ => configured,
    };
    Ok(Geometry { color_format, stride, slice_height, crop_left, crop_top, width, height })
  }

  /// The picture in `buffer` from `offset`, as planes at display size
  /// (chroma crops land on even pixels for 4:2:0 content). Errs when the
  /// buffer is too small for the geometry or the colour format is neither
  /// NV12 nor planar I420.
  pub(crate) fn planes<'a>(&self, buffer: &'a [u8], offset: usize) -> Result<Planes<'a>, String> {
    let (w, h) = (self.width as usize, self.height as usize);
    let (cw, ch) = (self.width.div_ceil(2) as usize, self.height.div_ceil(2) as usize);
    let src = buffer.get(offset..).ok_or("output buffer offset out of bounds")?;
    let stride = self.stride;
    let y_base = self.crop_top * stride + self.crop_left;
    let chroma_base = stride * self.slice_height;
    let y_span = span(h, stride, w);
    let chroma = match self.color_format {
      COLOR_NV12 => {
        let uv_base = chroma_base + (self.crop_top / 2) * stride + self.crop_left;
        let uv_span = span(ch, stride, cw * 2);
        let need = (uv_base + ch.saturating_sub(1) * stride + cw * 2).max(y_base + h.saturating_sub(1) * stride + w);
        if src.len() < need {
          return Err(format!("output buffer too small: {} < {need}", src.len()));
        }
        Chroma::Interleaved(Plane { data: &src[uv_base..uv_base + uv_span], stride })
      }
      COLOR_I420 => {
        let cstride = stride / 2;
        let cslice = self.slice_height / 2;
        let u_base = chroma_base + (self.crop_top / 2) * cstride + self.crop_left / 2;
        let v_base = chroma_base + cstride * cslice + (self.crop_top / 2) * cstride + self.crop_left / 2;
        let c_span = span(ch, cstride, cw);
        let need = (v_base + ch.saturating_sub(1) * cstride + cw).max(y_base + h.saturating_sub(1) * stride + w);
        if src.len() < need {
          return Err(format!("output buffer too small: {} < {need}", src.len()));
        }
        Chroma::Planar {
          u: Plane { data: &src[u_base..u_base + c_span], stride: cstride },
          v: Plane { data: &src[v_base..v_base + c_span], stride: cstride },
        }
      }
      other => return Err(format!("unsupported decoder color-format {other} (expected 21 NV12 or 19 planar)")),
    };
    Ok(Planes {
      width: self.width,
      height: self.height,
      y: Plane { data: &src[y_base..y_base + y_span], stride },
      chroma,
    })
  }
}

// The bytes `rows` rows of `row_bytes` take at `stride` apart: the last
// row ends where its bytes do.
#[cfg(any(target_os = "android", test))]
fn span(rows: usize, stride: usize, row_bytes: usize) -> usize {
  match rows {
    0 => 0,
    rows => (rows - 1) * stride + row_bytes,
  }
}
