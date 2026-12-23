// The plane player: a platform decoder (`ore::video_codec`) rendering
// straight into the platform's video plane (`ore::video_plane`), which the
// compositor presents. No frame ever reaches Rust - each decoded picture is
// handed to the plane with the system time it is due at, and the
// compositor latches it on that vsync. Our frame loop is not involved at
// all (okf/done/android-video-punch-through.md).
//
// This file is the surface presenter the shared worker (worker.rs) drives:
// the codec input step, one output held until the worker releases or
// discards it, and the release snapped onto the display's vsync grid. The
// presenter's host owns the decoder, and the decoder owns the plane after
// its codec, so dropping the host on the worker releases the surface first
// and then removes the view; the worker's exit (`Shared::exited`) is what a
// successor that needs the platform's one plane waits for. Compiled on
// every target: where the platform has no plane, none can be created.

use std::rc::Rc;
use std::time::Duration;

use ore::video_codec::{DecodeTarget, Decoder};
use ore::video_plane::VideoPlane;

use super::audio::AudioOutput;
use super::platform_codec::{feed, open_with_retry, PlatformDecoder, PlatformOutput};
use super::reader::Reader;
use super::transport::{Clock, VsyncGrid, RELEASE_LEAD_NS};
use super::worker::{Feed, LostSampler, Picture, Player, Presenter, PresenterHost};
use super::StreamError;

/// Open a plane player: decode the stream `reader` delivers into `plane`,
/// snapping release times onto `vsync` when the display's grid is known,
/// and its audio track (when the stream has one and the caller provides an
/// `audio` output for it) into that output. The player owns the plane from
/// here: its worker drops it after the codec has released the surface, so
/// the plane's drop may remove the view. Playback starts paused. A decoder
/// that cannot be opened ends the stream (`finished` goes true, the reason
/// is logged and published). `lost` reports the surface gone.
pub fn open(
  reader: Reader,
  plane: VideoPlane,
  vsync: Option<VsyncGrid>,
  audio: Option<AudioOutput>,
  lost: LostSampler,
) -> Result<Player, String> {
  let info = reader.info().ok_or("stream not opened")?;
  let (codec, width, height) = (info.codec, info.width, info.height);
  let make = Box::new(move || {
    let plane = Rc::new(plane);
    let decoder = open_with_retry(|| Decoder::open(codec.into(), width, height, DecodeTarget::Plane(plane.clone())))?;
    Ok(Box::new(SurfaceHost { decoder, vsync }) as Box<dyn PresenterHost>)
  });
  Player::open("sol-video-plane", reader, make, Clock::monotonic(), audio, lost)
}

/// What the surface presenter borrows for the run: the decoder (which
/// holds the plane until its codec is gone) and the display's vsync grid,
/// when the plane's owner could read it.
pub(crate) struct SurfaceHost<D: PlatformDecoder> {
  pub(crate) decoder: D,
  pub(crate) vsync: Option<VsyncGrid>,
}

impl<D: PlatformDecoder + 'static> PresenterHost for SurfaceHost<D> {
  fn presenter(&mut self) -> Box<dyn Presenter + '_> {
    Box::new(SurfacePresenter { decoder: &self.decoder, vsync: &self.vsync, held: None })
  }
}

struct SurfacePresenter<'d, D: PlatformDecoder> {
  decoder: &'d D,
  vsync: &'d Option<VsyncGrid>,
  // The output made current by `next`, until it is released or discarded.
  held: Option<D::Output<'d>>,
}

impl<'d, D: PlatformDecoder> SurfacePresenter<'d, D> {
  fn take_held(&mut self) -> Result<D::Output<'d>, String> {
    self.held.take().ok_or_else(|| "no picture is current".to_string())
  }
}

impl<D: PlatformDecoder> Presenter for SurfacePresenter<'_, D> {
  fn feed(&mut self, reader: &Reader) -> Result<Feed, StreamError> {
    feed(self.decoder, reader)
  }

  fn next(&mut self, wait: Duration) -> Result<Option<Picture>, StreamError> {
    if self.held.is_some() {
      return Err(StreamError::decode("a picture is already current"));
    }
    // A codec error mid-stream is a decode error. When the surface went
    // away beneath the codec, the worker ends the stream as lost instead.
    let Some(output) = self.decoder.output(wait).map_err(StreamError::decode)? else {
      return Ok(None);
    };
    let picture = Picture { pts_us: output.pts_us(), eos: output.end_of_stream(), empty: !output.has_picture() };
    self.held = Some(output);
    Ok(Some(picture))
  }

  fn snap(&self, due_ns: i64) -> i64 {
    match self.vsync {
      Some(grid) => grid.snap(due_ns),
      None => due_ns,
    }
  }

  fn release_at(&mut self, release_ns: i64) -> Result<(), String> {
    self.take_held()?.release_at(release_ns)
  }

  fn discard(&mut self) -> Result<(), String> {
    self.take_held()?.discard()
  }

  fn flush(&mut self) -> Result<(), String> {
    // The held output goes back unshown, then the flush returns every
    // other buffer to the codec.
    self.held = None;
    self.decoder.flush()
  }

  fn lead_ns(&self) -> i64 {
    self.vsync.as_ref().map_or(RELEASE_LEAD_NS, VsyncGrid::lead_ns)
  }
}
