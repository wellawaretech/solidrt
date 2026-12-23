//! The Android backend of `video_codec`: AMediaCodec through the ndk crate's
//! safe API, `video/x-vnd.on2.vp9` or `video/x-vnd.on2.vp8`.
//!
//! Decode: buffer mode lends the codec's output buffer as planes (probed on
//! the Philips TPM171E 2026-08-12 with AVC, okf/backlog/video-playback.md:
//! the buffer tap emits an honest layout, color-format 21 = NV12 with
//! stride and slice height padded; surface-attached taps are per-device
//! untrustworthy and are not used); plane mode configures the codec with
//! the video plane's surface and hands each picture to it with the time it
//! is due. The TV's VP9 decoder (OMX.MTK.VIDEO.DECODER.VP9, up to
//! 4096x2304) is the same OMX family, and every Android device has at least
//! the platform's software VP8 and VP9 decoders behind these mimes. Neither
//! codec has out-of-band parameter sets, so there is no csd: the codec
//! takes the container's samples as they are, VP9 superframes included.
//!
//! Encode: the platform's first encoder for the codec's mime (hardware
//! where the device has one, the platform's software encoder otherwise).
//! The input colour format is the first the codec configures with: planar
//! I420, which the frames already are, else NV12 with the chroma
//! interleaved in the copy into the input buffer. Nothing here needs an API
//! above 26 (the TV's), so the keyframe request and the bitrate change go
//! through `setParameters` with the documented keys.

use std::cell::Cell;
use std::mem::MaybeUninit;
use std::rc::Rc;
use std::time::Duration;

use ndk::media::media_codec::{
  BufferInfo, DequeuedInputBufferResult, DequeuedOutputBufferInfoResult, InputBuffer, MediaCodec, MediaCodecDirection,
  OutputBuffer,
};
use ndk::media::media_format::MediaFormat;

use super::{
  CodecError, DecodeTarget, EncoderConfig, Geometry, Packet, Planes, RateControl, VideoCodec, COLOR_I420, COLOR_NV12,
};
use crate::video_plane::VideoPlane;

/// The MediaCodec mime for VP9 (MediaFormat.MIMETYPE_VIDEO_VP9).
const MIME_VP9: &str = "video/x-vnd.on2.vp9";
/// The MediaCodec mime for VP8 (MediaFormat.MIMETYPE_VIDEO_VP8).
const MIME_VP8: &str = "video/x-vnd.on2.vp8";
const FLAG_END_OF_STREAM: u32 = ndk_sys::AMEDIACODEC_BUFFER_FLAG_END_OF_STREAM;
const FLAG_CODEC_CONFIG: u32 = ndk_sys::AMEDIACODEC_BUFFER_FLAG_CODEC_CONFIG;
const FLAG_KEY_FRAME: u32 = ndk_sys::AMEDIACODEC_BUFFER_FLAG_KEY_FRAME;

// The encoder's input colour formats, tried in this order: the frames
// arrive as I420.
const INPUT_COLOR_FORMATS: [i32; 2] = [COLOR_I420, COLOR_NV12];
// MediaCodecInfo.EncoderCapabilities bitrate modes: 1 = VBR, 2 = CBR.
const BITRATE_MODE_VBR: i32 = 1;
const BITRATE_MODE_CBR: i32 = 2;
// MediaFormat.KEY_PRIORITY: 0 asks for realtime scheduling of the codec.
const PRIORITY_REALTIME: i32 = 0;
const US_PER_S: i64 = 1_000_000;

// How long one wait of the encoder for a free input buffer lasts; each is
// followed by a drain of the outputs, which is what frees inputs on a codec
// that holds them until its outputs are taken. The waits add up to the
// configured stall timeout.
const INPUT_WAIT: Duration = Duration::from_millis(50);
// The encoder's flush drains until the end-of-stream flag comes out, one
// wait of this at a time, up to the configured flush timeout.
const FLUSH_WAIT: Duration = Duration::from_millis(100);

pub(super) fn decoder_supported() -> bool {
  true
}

pub(super) fn encoder_supported() -> bool {
  true
}

pub(super) fn has_encoder(codec: VideoCodec) -> bool {
  MediaCodec::from_encoder_type(mime(codec)).is_some()
}

/// The MediaCodec mime of `codec`.
fn mime(codec: VideoCodec) -> &'static str {
  match codec {
    VideoCodec::Vp8 => MIME_VP8,
    VideoCodec::Vp9 => MIME_VP9,
  }
}

pub(super) struct Decoder {
  // Field order is drop order: the codec (deleted, releasing the plane's
  // surface) before the plane (whose drop removes the view).
  codec: MediaCodec,
  plane: Option<Rc<VideoPlane>>,
  configured: (u32, u32),
  // The output geometry, buffer mode only: read at the format-changed
  // event, or on demand for a codec that skips it.
  geometry: Cell<Option<Geometry>>,
  // Counts the flushes. An output remembers the count it came out under:
  // after a flush the codec owns its buffer again (and may hand the index
  // out anew), so the output is void and gives nothing back.
  flushes: Cell<u64>,
}

impl Decoder {
  pub(super) fn open(codec: VideoCodec, width: u32, height: u32, target: DecodeTarget) -> Result<Decoder, CodecError> {
    let plane = match target {
      DecodeTarget::Buffers => None,
      DecodeTarget::Plane(plane) => Some(plane),
    };
    let mime = mime(codec);
    let media = MediaCodec::from_decoder_type(mime)
      .ok_or_else(|| CodecError::unsupported(format!("no {mime} decoder on this device")))?;
    let mut format = MediaFormat::new();
    format.set_str("mime", mime);
    format.set_i32("width", width as i32);
    format.set_i32("height", height as i32);
    media
      .configure(&format, plane.as_deref().map(VideoPlane::native_window), MediaCodecDirection::Decoder)
      .map_err(|e| CodecError::failed(format!("configure {mime} decoder: {e:?}")))?;
    media.start().map_err(|e| CodecError::failed(format!("start {mime} decoder: {e:?}")))?;
    Ok(Decoder { codec: media, plane, configured: (width, height), geometry: Cell::new(None), flushes: Cell::new(0) })
  }

  pub(super) fn input(&self, wait: Duration) -> Result<Option<Input<'_>>, CodecError> {
    match self.codec.dequeue_input_buffer(wait) {
      Ok(DequeuedInputBufferResult::Buffer(mut buffer)) => {
        let capacity = buffer.buffer_mut().len();
        Ok(Some(Input { codec: &self.codec, buffer, capacity }))
      }
      Ok(DequeuedInputBufferResult::TryAgainLater) => Ok(None),
      Err(e) => Err(CodecError::failed(format!("dequeue input: {e:?}"))),
    }
  }

  pub(super) fn output(&self, wait: Duration) -> Result<Option<Output<'_>>, CodecError> {
    let buffers = self.plane.is_none();
    loop {
      let dequeued =
        self.codec.dequeue_output_buffer(wait).map_err(|e| CodecError::failed(format!("dequeue output: {e:?}")))?;
      match dequeued {
        DequeuedOutputBufferInfoResult::Buffer(buffer) => {
          let info = *buffer.info();
          // Built first, so an error below gives the buffer back.
          let mut output = Output {
            codec: &self.codec,
            buffer: Some(buffer),
            info,
            geometry: None,
            flushes: &self.flushes,
            generation: self.flushes.get(),
          };
          if buffers && output.has_picture() {
            output.geometry = Some(match self.geometry.get() {
              Some(geometry) => geometry,
              // Some codecs skip the format-changed event; read on demand.
              None => self.read_geometry()?,
            });
          }
          return Ok(Some(output));
        }
        DequeuedOutputBufferInfoResult::OutputFormatChanged if buffers => {
          self.read_geometry()?;
        }
        DequeuedOutputBufferInfoResult::OutputBuffersChanged if buffers => {}
        // On a plane the picture's geometry is the surface's: the call ends
        // here, as a wait with nothing ready.
        DequeuedOutputBufferInfoResult::OutputFormatChanged
        | DequeuedOutputBufferInfoResult::OutputBuffersChanged
        | DequeuedOutputBufferInfoResult::TryAgainLater => return Ok(None),
      }
    }
  }

  pub(super) fn flush(&self) -> Result<(), CodecError> {
    self.flushes.set(self.flushes.get() + 1);
    self.codec.flush().map_err(|e| CodecError::failed(format!("flush: {e:?}")))
  }

  fn read_geometry(&self) -> Result<Geometry, CodecError> {
    let format = self.codec.output_format();
    let geometry = Geometry::from_keys(|key| format.i32(key), self.configured).map_err(CodecError::failed)?;
    self.geometry.set(Some(geometry));
    Ok(geometry)
  }
}

pub(super) struct Input<'d> {
  codec: &'d MediaCodec,
  buffer: InputBuffer<'d>,
  capacity: usize,
}

impl Input<'_> {
  pub(super) fn capacity(&self) -> usize {
    self.capacity
  }

  pub(super) fn queue(mut self, data: &[u8], pts_us: i64) -> Result<(), CodecError> {
    copy_into(self.buffer.buffer_mut(), data).map_err(CodecError::failed)?;
    self
      .codec
      .queue_input_buffer(self.buffer, 0, data.len(), pts_us.max(0) as u64, 0)
      .map_err(|e| CodecError::failed(format!("queue input: {e:?}")))
  }

  pub(super) fn end(self) -> Result<(), CodecError> {
    self
      .codec
      .queue_input_buffer(self.buffer, 0, 0, 0, FLAG_END_OF_STREAM)
      .map_err(|e| CodecError::failed(format!("queue input: {e:?}")))
  }
}

pub(super) struct Output<'d> {
  codec: &'d MediaCodec,
  // The codec's buffer until the output is released, discarded or dropped
  // (ndk's OutputBuffer has no Drop of its own).
  buffer: Option<OutputBuffer<'d>>,
  info: BufferInfo,
  // The picture's geometry in buffer mode; None on a plane or without a
  // picture.
  geometry: Option<Geometry>,
  // The decoder's flush count, and the count this output came out under.
  flushes: &'d Cell<u64>,
  generation: u64,
}

impl<'d> Output<'d> {
  // The buffer, unless a flush since the dequeue voided it.
  fn take_buffer(&mut self) -> Result<OutputBuffer<'d>, CodecError> {
    let buffer = self.buffer.take().expect("an output holds its buffer until it is released");
    if self.flushes.get() != self.generation {
      return Err(CodecError::failed("release output: the output was voided by a flush"));
    }
    Ok(buffer)
  }

  pub(super) fn pts_us(&self) -> i64 {
    self.info.presentation_time_us()
  }

  pub(super) fn end_of_stream(&self) -> bool {
    self.info.flags() & FLAG_END_OF_STREAM != 0
  }

  pub(super) fn has_picture(&self) -> bool {
    self.info.size() > 0 && self.info.flags() & FLAG_CODEC_CONFIG == 0
  }

  pub(super) fn planes(&self) -> Result<Planes<'_>, CodecError> {
    if self.flushes.get() != self.generation {
      return Err(CodecError::failed("read output: the output was voided by a flush"));
    }
    let geometry = self.geometry.ok_or_else(|| CodecError::failed("no picture in the output's buffer"))?;
    let buffer = self.buffer.as_ref().expect("an output holds its buffer until it is released");
    geometry.planes(buffer.buffer(), self.info.offset() as usize).map_err(CodecError::failed)
  }

  pub(super) fn release_at(mut self, at_ns: i64) -> Result<(), CodecError> {
    let buffer = self.take_buffer()?;
    self
      .codec
      .release_output_buffer_at_time(buffer, at_ns)
      .map_err(|e| CodecError::failed(format!("release output: {e:?}")))
  }

  pub(super) fn discard(mut self) -> Result<(), CodecError> {
    let buffer = self.take_buffer()?;
    self.codec.release_output_buffer(buffer, false).map_err(|e| CodecError::failed(format!("release output: {e:?}")))
  }
}

impl Drop for Output<'_> {
  fn drop(&mut self) {
    // Dropped unreleased: back to the codec unshown, unless a flush already
    // took it back. A failure leaves the buffer to the next flush, which
    // reclaims every buffer.
    if let Some(buffer) = self.buffer.take() {
      if self.flushes.get() == self.generation {
        let _ = self.codec.release_output_buffer(buffer, false);
      }
    }
  }
}

pub(super) struct Encoder {
  codec: MediaCodec,
  // The codec's mime, for the log lines.
  mime: &'static str,
  width: u32,
  height: u32,
  color_format: i32,
  // Chroma scratch for the NV12 interleave (empty on an I420 codec).
  nv12: Vec<u8>,
  ended: bool,
  stall_timeout: Duration,
  flush_timeout: Duration,
}

impl Encoder {
  /// Create, configure and start the platform's `codec` encoder for
  /// `config`. A device with no encoder for the codec errs with that, as it
  /// is; one whose encoder takes neither input colour format errs with the
  /// last configure error.
  pub(super) fn open(codec: VideoCodec, config: &EncoderConfig) -> Result<Encoder, CodecError> {
    if config.width == 0 || config.height == 0 {
      return Err(CodecError::failed("encoder size must be at least 1x1"));
    }
    let mime = mime(codec);
    let mut last = String::new();
    for &color_format in &INPUT_COLOR_FORMATS {
      let created = create(mime)?;
      match configure(created, mime, config, color_format) {
        Ok(media) => {
          log::info!(
            "[ore] {mime} encoder opened: {}x{}, input colour format {color_format}",
            config.width,
            config.height
          );
          return Ok(Encoder {
            codec: media,
            mime,
            width: config.width,
            height: config.height,
            color_format,
            nv12: Vec::new(),
            ended: false,
            stall_timeout: config.stall_timeout,
            flush_timeout: config.flush_timeout,
          });
        }
        Err(e) => last = e,
      }
    }
    Err(CodecError::failed(format!("no {mime} encoder takes a planar or semi-planar input: {last}")))
  }

  pub(super) fn encode(
    &mut self,
    i420: &[u8],
    pts_us: i64,
    force_keyframe: bool,
    out: &mut dyn FnMut(Packet<'_>),
  ) -> Result<(), CodecError> {
    if self.ended {
      return Err(CodecError::failed("the encoder was flushed"));
    }
    let (width, height) = (self.width, self.height);
    let expected = i420_size(width, height);
    if i420.len() != expected {
      return Err(CodecError::failed(format!(
        "frame of {} bytes is not {width}x{height} I420 ({expected})",
        i420.len()
      )));
    }
    if force_keyframe {
      let mut params = MediaFormat::new();
      params.set_i32("request-sync", 0);
      self.codec.set_parameters(params).map_err(|e| CodecError::failed(format!("request a keyframe: {e:?}")))?;
    }
    if self.color_format == COLOR_I420 {
      self.queue(pts_us, 0, |target| copy_into(target, i420), out)?;
    } else {
      // NV12: the luma as it is, then the chroma interleaved.
      let luma = width as usize * height as usize;
      let (u, v) = i420[luma..].split_at((i420.len() - luma) / 2);
      self.nv12.clear();
      self.nv12.reserve(i420.len());
      self.nv12.extend_from_slice(&i420[..luma]);
      for (u, v) in u.iter().zip(v) {
        self.nv12.push(*u);
        self.nv12.push(*v);
      }
      self.queue(pts_us, 0, |target| copy_into(target, &self.nv12), out)?;
    }
    self.drain(Duration::ZERO, out)?;
    Ok(())
  }

  pub(super) fn flush(&mut self, out: &mut dyn FnMut(Packet<'_>)) -> Result<(), CodecError> {
    if self.ended {
      return Ok(());
    }
    self.ended = true;
    self.queue(0, FLAG_END_OF_STREAM, |_| Ok(0), out)?;
    for _ in 0..waits(self.flush_timeout, FLUSH_WAIT) {
      if self.drain(FLUSH_WAIT, out)? {
        return Ok(());
      }
    }
    log::warn!("[ore] {} encoder did not finish its stream in time; the clip ends with what came out", self.mime);
    Ok(())
  }

  pub(super) fn set_bitrate(&mut self, bitrate_bps: u32) -> Result<(), CodecError> {
    let mut params = MediaFormat::new();
    params.set_i32("video-bitrate", bitrate_bps.min(i32::MAX as u32) as i32);
    self.codec.set_parameters(params).map_err(|e| CodecError::failed(format!("set bitrate: {e:?}")))
  }

  /// Every output the codec has ready within `wait`, through `out`; true
  /// when the end-of-stream came out.
  fn drain(&self, wait: Duration, out: &mut dyn FnMut(Packet<'_>)) -> Result<bool, CodecError> {
    loop {
      let dequeued =
        self.codec.dequeue_output_buffer(wait).map_err(|e| CodecError::failed(format!("dequeue output: {e:?}")))?;
      match dequeued {
        DequeuedOutputBufferInfoResult::Buffer(buf) => {
          let info = *buf.info();
          let eos = info.flags() & FLAG_END_OF_STREAM != 0;
          if info.size() > 0 && info.flags() & FLAG_CODEC_CONFIG == 0 {
            let (offset, size) = (info.offset().max(0) as usize, info.size() as usize);
            let data = buf.buffer().get(offset..offset + size).ok_or_else(|| {
              CodecError::failed(format!("output buffer of {} bytes holds no {size} at {offset}", buf.buffer().len()))
            })?;
            out(Packet { pts_us: info.presentation_time_us(), keyframe: info.flags() & FLAG_KEY_FRAME != 0, data });
          }
          self
            .codec
            .release_output_buffer(buf, false)
            .map_err(|e| CodecError::failed(format!("release output: {e:?}")))?;
          if eos {
            return Ok(true);
          }
        }
        DequeuedOutputBufferInfoResult::OutputFormatChanged | DequeuedOutputBufferInfoResult::OutputBuffersChanged => {}
        DequeuedOutputBufferInfoResult::TryAgainLater => return Ok(false),
      }
    }
  }

  /// Queue `fill` into the next free input buffer with `pts_us` and
  /// `flags`, draining outputs between waits (what frees an input on a
  /// codec that holds them until its outputs are taken), up to the stall
  /// timeout.
  fn queue(
    &self,
    pts_us: i64,
    flags: u32,
    fill: impl Fn(&mut [MaybeUninit<u8>]) -> Result<usize, String>,
    out: &mut dyn FnMut(Packet<'_>),
  ) -> Result<(), CodecError> {
    for _ in 0..waits(self.stall_timeout, INPUT_WAIT) {
      let dequeued =
        self.codec.dequeue_input_buffer(INPUT_WAIT).map_err(|e| CodecError::failed(format!("dequeue input: {e:?}")))?;
      match dequeued {
        DequeuedInputBufferResult::Buffer(mut buf) => {
          let size = fill(buf.buffer_mut()).map_err(CodecError::failed)?;
          return self
            .codec
            .queue_input_buffer(buf, 0, size, pts_us.max(0) as u64, flags)
            .map_err(|e| CodecError::failed(format!("queue input: {e:?}")));
        }
        DequeuedInputBufferResult::TryAgainLater => {
          self.drain(Duration::ZERO, out)?;
        }
      }
    }
    Err(CodecError::failed(format!(
      "the encoder stalled: no input buffer freed in {} ms",
      self.stall_timeout.as_millis()
    )))
  }
}

impl Drop for Encoder {
  fn drop(&mut self) {
    // A stop before the delete the ndk handle does, so a codec mid-stream
    // releases its buffers in order.
    let _ = self.codec.stop();
  }
}

/// Create an encoder by type: the one error a device with no encoder for
/// the codec gives, reported as it is.
fn create(mime: &str) -> Result<MediaCodec, CodecError> {
  MediaCodec::from_encoder_type(mime)
    .ok_or_else(|| CodecError::unsupported(format!("no {mime} encoder on this device")))
}

/// Configure and start `codec` for `config` with the input colour format
/// `color_format`.
fn configure(codec: MediaCodec, mime: &str, config: &EncoderConfig, color_format: i32) -> Result<MediaCodec, String> {
  let mut format = MediaFormat::new();
  format.set_str("mime", mime);
  format.set_i32("width", config.width as i32);
  format.set_i32("height", config.height as i32);
  format.set_i32("color-format", color_format);
  format.set_i32("bitrate", config.bitrate_bps.min(i32::MAX as u32) as i32);
  format.set_i32("frame-rate", config.frame_rate.max(1).min(i32::MAX as u32) as i32);
  // Whole seconds between keyframes, at least one (the key takes an int on
  // the API floor).
  let interval_s = (config.keyframe_interval_us.max(1) + US_PER_S - 1) / US_PER_S;
  format.set_i32("i-frame-interval", interval_s.min(i32::MAX as i64) as i32);
  format.set_i32(
    "bitrate-mode",
    match config.rate_control {
      RateControl::Variable => BITRATE_MODE_VBR,
      RateControl::Constant => BITRATE_MODE_CBR,
    },
  );
  format.set_i32("priority", PRIORITY_REALTIME);
  codec
    .configure(&format, None, MediaCodecDirection::Encoder)
    .map_err(|e| format!("configure {mime} encoder with colour format {color_format}: {e:?}"))?;
  codec.start().map_err(|e| format!("start {mime} encoder: {e:?}"))?;
  Ok(codec)
}

/// Copy `data` into a codec input buffer; its length, or an error when the
/// buffer is too small for it.
fn copy_into(target: &mut [MaybeUninit<u8>], data: &[u8]) -> Result<usize, String> {
  if target.len() < data.len() {
    return Err(format!("input buffer too small: {} < {}", target.len(), data.len()));
  }
  for (dst, src) in target.iter_mut().zip(data) {
    dst.write(*src);
  }
  Ok(data.len())
}

/// The byte length of a tightly packed I420 frame at `width` x `height`.
fn i420_size(width: u32, height: u32) -> usize {
  let (cw, ch) = (width.div_ceil(2) as usize, height.div_ceil(2) as usize);
  width as usize * height as usize + cw * ch * 2
}

/// How many waits of `step` fill `timeout`, at least one.
fn waits(timeout: Duration, step: Duration) -> u32 {
  timeout.as_nanos().div_ceil(step.as_nanos()).clamp(1, u32::MAX as u128) as u32
}
