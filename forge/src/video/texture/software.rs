// The texture player's software path: libvpx (the vendored decoder, where
// build.rs links it, the `vpx` cfg) as a synchronous decoder over the frame
// sink. A platform decoder is asynchronous and has a presenter of its own
// (platform_codec.rs).

use std::collections::VecDeque;
use std::time::Duration;

use super::sink_lead_ns;
use crate::video::reader::{Next, Reader};
use crate::video::transport::FrameSink;
use crate::video::vpx::VpxDecoder;
use crate::video::worker::{Feed, Picture, Presenter, PresenterHost};
use crate::video::{StreamError, VideoCodec, VideoDecoder, YuvFrame};

// Decoded frames the presenter holds ahead of the worker: two, since a
// 1080p frame is 3 MB and the sink queues ahead of it. The reader's queue
// is the real lookahead.
const PRESENTER_QUEUE: usize = 2;

/// The libvpx decoder for `codec` at `width` x `height` under the
/// presenter below.
pub(super) fn make_presenter(
  codec: VideoCodec,
  width: u32,
  height: u32,
  sink: Box<dyn FrameSink>,
) -> Result<Box<dyn PresenterHost>, StreamError> {
  let decoder = VpxDecoder::new(codec, width, height).map_err(StreamError::decode)?;
  Ok(Box::new(DecoderPresenter::new(decoder, sink)))
}

// A decoded picture in the presenter's queue, or the stream's end behind
// the last one.
enum Slot {
  Frame(YuvFrame),
  End { pts_us: i64 },
}

/// A synchronous decoder over a frame sink: `feed` decodes the one coded
/// frame it takes into a small queue, `next` pops it, `release_at` pushes
/// it to the sink with its due time. Owns everything it needs, so it is its
/// own host.
struct DecoderPresenter<D: VideoDecoder> {
  decoder: D,
  sink: Box<dyn FrameSink>,
  queue: VecDeque<Slot>,
  // The picture made current by `next`, with whether it is the stream's
  // last (the end goes to the sink when it is released or discarded).
  current: Option<(Option<YuvFrame>, bool)>,
  last_pts_us: i64,
}

impl<D: VideoDecoder> DecoderPresenter<D> {
  fn new(decoder: D, sink: Box<dyn FrameSink>) -> Self {
    DecoderPresenter { decoder, sink, queue: VecDeque::new(), current: None, last_pts_us: 0 }
  }

  fn queue_frames(&mut self, frames: Vec<YuvFrame>) {
    for frame in frames {
      self.last_pts_us = frame.pts_us;
      self.queue.push_back(Slot::Frame(frame));
    }
  }

  fn take_current(&mut self) -> Result<(Option<YuvFrame>, bool), String> {
    self.current.take().ok_or_else(|| "no picture is current".to_string())
  }
}

impl<D: VideoDecoder> Presenter for DecoderPresenter<D> {
  fn feed(&mut self, reader: &Reader) -> Result<Feed, StreamError> {
    if self.queue.len() >= PRESENTER_QUEUE {
      return Ok(Feed::Full);
    }
    match reader.next_video() {
      Next::Packet(au) => {
        match self.decoder.decode(&au) {
          Ok(frames) => self.queue_frames(frames),
          // Per-frame decode errors skip the frame (fail-soft playback:
          // one bad frame must not kill the stream).
          Err(e) => log::warn!("[forge::video] skipping frame at {}us: {e}", au.pts_us),
        }
        Ok(Feed::Took)
      }
      Next::Waiting => Ok(Feed::Waiting),
      Next::End => {
        match self.decoder.flush() {
          Ok(frames) => self.queue_frames(frames),
          Err(e) => log::warn!("[forge::video] {e}"),
        }
        self.queue.push_back(Slot::End { pts_us: self.last_pts_us });
        Ok(Feed::End)
      }
    }
  }

  fn next(&mut self, wait: Duration) -> Result<Option<Picture>, StreamError> {
    if self.current.is_some() {
      return Err(StreamError::decode("a picture is already current"));
    }
    match self.queue.pop_front() {
      Some(Slot::Frame(frame)) => {
        let pts_us = frame.pts_us;
        self.current = Some((Some(frame), false));
        Ok(Some(Picture { pts_us, eos: false, empty: false }))
      }
      Some(Slot::End { pts_us }) => {
        self.current = Some((None, true));
        Ok(Some(Picture { pts_us, eos: true, empty: true }))
      }
      // Nothing decoded: the reader had nothing to feed. Pace the pass the
      // way a codec's output wait does.
      None => {
        std::thread::sleep(wait);
        Ok(None)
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
    self.queue.clear();
    self.current = None;
    // Drain what the decoder holds; the keyframe the seek lands on resets
    // its reference state.
    if let Err(e) = self.decoder.flush() {
      log::warn!("[forge::video] flush: {e}");
    }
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

impl<D: VideoDecoder> PresenterHost for DecoderPresenter<D> {
  fn presenter(&mut self) -> Box<dyn Presenter + '_> {
    Box::new(self)
  }
}
