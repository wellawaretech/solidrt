// The portable half of a platform decoder (`ore::video_codec`, MediaCodec
// on Android): the input step both presenters share, the buffer-mode
// presenter over a frame sink, the packing of a lent picture into the
// tightly packed frame contract, and the retry across a clip handover. It
// reaches the codec through a crate-private port, implemented below for
// ore's types and in forge's tests for a fake: the policy here is the same
// on every platform and is tested on the host.
//
// The codec's padded output (stride, slice height, crop) arrives as lent
// planes and is packed into NV12 during the one copy out of the codec's
// buffer; planar output (I420) is interleaved to NV12 in the same pass, so
// every device feeds the same layout downstream.

use std::time::Duration;

use ore::video_codec::{Chroma, CodecError, CodecErrorKind, Plane, Planes};

use super::reader::{Next, Reader};
use super::texture::sink_lead_ns;
use super::transport::FrameSink;
use super::worker::{Feed, Picture, Presenter, PresenterHost};
use super::{PixelLayout, StreamError, VideoCodec, YuvFrame};

// A hardware decoder is a limited resource: the target TV allows two VP9
// instances, so switching clips - where the incoming player is built before
// the outgoing one is closed - can find them both taken. Retry across that
// handover rather than failing a clip for a codec that is about to be free.
// Total wait stays well inside the time a player takes to start.
pub(crate) const DECODER_ATTEMPTS: u32 = 10;
const DECODER_RETRY_MS: u64 = 50;

/// A platform decoder as the presenters drive it: the calls of
/// `ore::video_codec::Decoder`, with the errors as their messages.
pub(crate) trait PlatformDecoder {
  type Input<'d>: PlatformInput
  where
    Self: 'd;
  type Output<'d>: PlatformOutput
  where
    Self: 'd;
  /// A free input slot within `wait`; None when the codec holds all it can.
  fn input(&self, wait: Duration) -> Result<Option<Self::Input<'_>>, String>;
  /// The next output within `wait`; None when none is ready.
  fn output(&self, wait: Duration) -> Result<Option<Self::Output<'_>>, String>;
  /// Forget everything queued or in flight.
  fn flush(&self) -> Result<(), String>;
}

/// A free input slot (`ore::video_codec::Input`).
pub(crate) trait PlatformInput {
  fn capacity(&self) -> usize;
  fn queue(self, data: &[u8], pts_us: i64) -> Result<(), String>;
  fn end(self) -> Result<(), String>;
}

/// One decoder output (`ore::video_codec::Output`): given back unshown when
/// dropped unreleased.
pub(crate) trait PlatformOutput {
  fn pts_us(&self) -> i64;
  fn end_of_stream(&self) -> bool;
  fn has_picture(&self) -> bool;
  fn planes(&self) -> Result<Planes<'_>, String>;
  fn release_at(self, at_ns: i64) -> Result<(), String>;
  fn discard(self) -> Result<(), String>;
}

impl PlatformDecoder for ore::video_codec::Decoder {
  type Input<'d> = ore::video_codec::Input<'d>;
  type Output<'d> = ore::video_codec::Output<'d>;

  fn input(&self, wait: Duration) -> Result<Option<Self::Input<'_>>, String> {
    ore::video_codec::Decoder::input(self, wait).map_err(|e| e.message)
  }

  fn output(&self, wait: Duration) -> Result<Option<Self::Output<'_>>, String> {
    ore::video_codec::Decoder::output(self, wait).map_err(|e| e.message)
  }

  fn flush(&self) -> Result<(), String> {
    ore::video_codec::Decoder::flush(self).map_err(|e| e.message)
  }
}

impl PlatformInput for ore::video_codec::Input<'_> {
  fn capacity(&self) -> usize {
    ore::video_codec::Input::capacity(self)
  }

  fn queue(self, data: &[u8], pts_us: i64) -> Result<(), String> {
    ore::video_codec::Input::queue(self, data, pts_us).map_err(|e| e.message)
  }

  fn end(self) -> Result<(), String> {
    ore::video_codec::Input::end(self).map_err(|e| e.message)
  }
}

impl PlatformOutput for ore::video_codec::Output<'_> {
  fn pts_us(&self) -> i64 {
    ore::video_codec::Output::pts_us(self)
  }

  fn end_of_stream(&self) -> bool {
    ore::video_codec::Output::end_of_stream(self)
  }

  fn has_picture(&self) -> bool {
    ore::video_codec::Output::has_picture(self)
  }

  fn planes(&self) -> Result<Planes<'_>, String> {
    ore::video_codec::Output::planes(self).map_err(|e| e.message)
  }

  fn release_at(self, at_ns: i64) -> Result<(), String> {
    ore::video_codec::Output::release_at(self, at_ns).map_err(|e| e.message)
  }

  fn discard(self) -> Result<(), String> {
    ore::video_codec::Output::discard(self).map_err(|e| e.message)
  }
}

impl From<VideoCodec> for ore::video_codec::VideoCodec {
  fn from(codec: VideoCodec) -> ore::video_codec::VideoCodec {
    match codec {
      VideoCodec::Vp8 => ore::video_codec::VideoCodec::Vp8,
      VideoCodec::Vp9 => ore::video_codec::VideoCodec::Vp9,
    }
  }
}

/// Run a decoder constructor with the clip-handover retry above (used by
/// both decoder modes, on the worker), as the stream's failure when it does
/// not open. A codec the platform does not have (`Unsupported`) will not
/// appear in a handover: that answer ends the retry at once, as an
/// `unsupported` stream with ore's message as it is. Any other failure is
/// tried again; when every attempt fails the last one is a `decode` failure
/// with the attempts.
pub(crate) fn open_with_retry<T>(mut open: impl FnMut() -> Result<T, CodecError>) -> Result<T, StreamError> {
  let mut last = String::new();
  for attempt in 0..DECODER_ATTEMPTS {
    match open() {
      Ok(value) => return Ok(value),
      Err(e) if e.kind == CodecErrorKind::Unsupported => return Err(StreamError::unsupported(e.message)),
      Err(e) => last = e.message,
    }
    if attempt + 1 < DECODER_ATTEMPTS {
      std::thread::sleep(Duration::from_millis(DECODER_RETRY_MS));
    }
  }
  Err(StreamError::decode(format!("{last} (after {DECODER_ATTEMPTS} attempts)")))
}

/// The codec input step both presenters share (`Presenter::feed`): queue
/// one coded frame from the reader, or the end of the stream, into a free
/// input slot. The queue is looked at before a slot is taken: a slot taken
/// with nothing to put in it is lost until the next flush. A frame that
/// does not fit the slot is skipped (fail-soft), and the slot goes to the
/// next one; when that is not read yet, the slot is lost until a flush too.
pub(crate) fn feed<D: PlatformDecoder>(decoder: &D, reader: &Reader) -> Result<Feed, StreamError> {
  let ready = match reader.video_ready() {
    Next::Packet(()) => true,
    Next::End => false,
    Next::Waiting => return Ok(Feed::Waiting),
  };
  let input = match decoder.input(Duration::ZERO).map_err(StreamError::decode)? {
    Some(input) => input,
    None => return Ok(Feed::Refused { packet_waiting: ready }),
  };
  let next = if ready {
    loop {
      match reader.next_video() {
        Next::Packet(au) => {
          if input.capacity() < au.data.len() {
            log::warn!(
              "[forge::video] skipping frame at {}us: input buffer too small ({} < {})",
              au.pts_us,
              input.capacity(),
              au.data.len()
            );
            continue;
          }
          break Some(au);
        }
        Next::End => break None,
        // The queue is empty after the look: a seek emptied it, or the
        // frame it held was skipped. The slot is lost until the next flush,
        // which a seek brings at once.
        Next::Waiting => return Ok(Feed::Waiting),
      }
    }
  } else {
    None
  };
  match next {
    Some(au) => {
      input.queue(&au.data, au.pts_us.max(0)).map_err(StreamError::decode)?;
      Ok(Feed::Took)
    }
    None => {
      input.end().map_err(StreamError::decode)?;
      Ok(Feed::End)
    }
  }
}

/// The buffer-mode codec over a frame sink: `feed` is the shared input
/// step, `next` takes one output, packs its picture into a tightly packed
/// frame and gives the codec its buffer back at once, holding the frame
/// until the worker releases it to the sink or discards it. Owns everything
/// it needs, so it is its own host.
pub(crate) struct BufferPresenter<D: PlatformDecoder> {
  decoder: D,
  sink: Box<dyn FrameSink>,
  // The picture made current by `next`, with whether it is the stream's
  // last (the end goes to the sink when it is released or discarded).
  current: Option<(Option<YuvFrame>, bool)>,
}

impl<D: PlatformDecoder> BufferPresenter<D> {
  pub(crate) fn new(decoder: D, sink: Box<dyn FrameSink>) -> Self {
    BufferPresenter { decoder, sink, current: None }
  }

  fn take_current(&mut self) -> Result<(Option<YuvFrame>, bool), String> {
    self.current.take().ok_or_else(|| "no picture is current".to_string())
  }
}

impl<D: PlatformDecoder> Presenter for BufferPresenter<D> {
  fn feed(&mut self, reader: &Reader) -> Result<Feed, StreamError> {
    feed(&self.decoder, reader)
  }

  fn next(&mut self, wait: Duration) -> Result<Option<Picture>, StreamError> {
    if self.current.is_some() {
      return Err(StreamError::decode("a picture is already current"));
    }
    loop {
      let Some(output) = self.decoder.output(wait).map_err(StreamError::decode)? else {
        return Ok(None);
      };
      let eos = output.end_of_stream();
      let pts_us = output.pts_us();
      let frame = if output.has_picture() {
        match output.planes().and_then(|planes| pack(&planes, pts_us)) {
          Ok(frame) => Some(frame),
          // A buffer that cannot be packed is skipped (fail-soft).
          Err(e) => {
            log::warn!("[forge::video] skipping frame at {pts_us}us: {e}");
            None
          }
        }
      } else {
        None
      };
      output.discard().map_err(StreamError::decode)?;
      match frame {
        Some(frame) => {
          self.current = Some((Some(frame), eos));
          return Ok(Some(Picture { pts_us, eos, empty: false }));
        }
        None if eos => {
          self.current = Some((None, true));
          return Ok(Some(Picture { pts_us, eos: true, empty: true }));
        }
        None => continue,
      }
    }
  }

  fn snap(&self, due_ns: i64) -> i64 {
    due_ns
  }

  fn release_at(&mut self, release_ns: i64) -> Result<(), String> {
    let (frame, eos) = self.take_current()?;
    if let Some(frame) = frame {
      self.sink.push(frame, release_ns);
    }
    if eos {
      self.sink.end();
    }
    Ok(())
  }

  fn discard(&mut self) -> Result<(), String> {
    let (_, eos) = self.take_current()?;
    if eos {
      self.sink.end();
    }
    Ok(())
  }

  fn flush(&mut self) -> Result<(), String> {
    self.current = None;
    self.decoder.flush()?;
    self.sink.flush();
    Ok(())
  }

  fn lead_ns(&self) -> i64 {
    sink_lead_ns(self.sink.as_ref())
  }

  fn set_playing(&mut self, playing: bool) {
    self.sink.set_playing(playing);
  }
}

impl<D: PlatformDecoder> PresenterHost for BufferPresenter<D> {
  fn presenter(&mut self) -> Box<dyn Presenter + '_> {
    Box::new(self)
  }
}

/// Pack a lent picture into one tightly packed NV12 frame (see
/// `PixelLayout`): the luma rows, then the chroma rows, planar chroma
/// interleaved on the way. Errs when a plane holds fewer rows than the
/// picture's size needs; never reads past one.
pub(crate) fn pack(planes: &Planes<'_>, pts_us: i64) -> Result<YuvFrame, String> {
  let (width, height) = (planes.width, planes.height);
  let (w, h) = (width as usize, height as usize);
  let (cw, ch) = (width.div_ceil(2) as usize, height.div_ceil(2) as usize);
  let mut data = Vec::with_capacity(PixelLayout::Nv12.frame_size(width, height));
  check_rows(&planes.y, h, w, "luma")?;
  for row in 0..h {
    data.extend_from_slice(&planes.y.data[row * planes.y.stride..][..w]);
  }
  match &planes.chroma {
    Chroma::Interleaved(uv) => {
      check_rows(uv, ch, cw * 2, "chroma")?;
      for row in 0..ch {
        data.extend_from_slice(&uv.data[row * uv.stride..][..cw * 2]);
      }
    }
    Chroma::Planar { u, v } => {
      check_rows(u, ch, cw, "U")?;
      check_rows(v, ch, cw, "V")?;
      for row in 0..ch {
        let u = &u.data[row * u.stride..][..cw];
        let v = &v.data[row * v.stride..][..cw];
        for (u, v) in u.iter().zip(v) {
          data.push(*u);
          data.push(*v);
        }
      }
    }
  }
  Ok(YuvFrame { pts_us, width, height, layout: PixelLayout::Nv12, data })
}

// Whether `plane` holds `rows` rows of `row_bytes` at its stride.
fn check_rows(plane: &Plane<'_>, rows: usize, row_bytes: usize, name: &str) -> Result<(), String> {
  let need = match rows {
    0 => 0,
    rows => (rows - 1) * plane.stride + row_bytes,
  };
  if plane.data.len() < need {
    return Err(format!("the {name} plane is too small: {} < {need}", plane.data.len()));
  }
  Ok(())
}
