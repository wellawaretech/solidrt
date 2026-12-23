// The texture player: a decoder's pictures as packed YUV frames, pushed
// to the compositor's latch with the time each is due
// (transport::FrameSink), from the shared worker (worker.rs). The
// compositor shows the newest due frame at its own cadence; nothing about
// the video runs on the caller's thread (okf/plans/video-texture-off-frame-
// loop.md). The presenter is the platform's decoder where ore has one
// (`ore::video_codec`, asynchronous: its presenter is platform_codec.rs's),
// else the vendored libvpx as a synchronous decoder over the sink
// (texture/software.rs, where build.rs links it).

use ore::video_codec::{DecodeTarget, Decoder};

use super::audio::AudioOutput;
use super::platform_codec::{open_with_retry, BufferPresenter};
use super::reader::Reader;
use super::transport::{Clock, FrameSink, RELEASE_LEAD_NS};
use super::worker::{Player, PresenterFactory, PresenterHost};
use super::{StreamError, VideoCodec};

#[cfg(vpx)]
mod software;

// How far ahead of its due time a frame is pushed to the sink, in the
// sink's refresh periods. The compositor here is the UI thread's frame
// build, which starts one period before the present and takes the frames
// due up to half a period after it (the latch's lookahead); the build's
// content check has to see the frame at its start, so the push leads by
// the build period plus the lookahead, rounded up to whole periods. One
// more than the plane's lead, whose compositor takes a hand-over up to
// the vsync itself. Measured on a 60 Hz desktop with 50 fps content: at
// one period half the frames were latched behind the check
// (videoLateLatches), at two none.
const TEXTURE_LEAD_PERIODS: i64 = 2;

/// Open a texture player: decode the stream `reader` delivers and push its
/// frames into `sink`, scheduled on `clock` (the compositor's own, so the
/// due times and the sink's deadlines agree), with its audio track (when
/// the stream has one and the caller provides `audio`) into that output.
/// Playback starts paused. A decoder that cannot be created ends the
/// stream (`finished` goes true, the reason is logged and published).
pub fn open(
  reader: Reader,
  sink: Box<dyn FrameSink>,
  clock: Clock,
  audio: Option<AudioOutput>,
) -> Result<Player, String> {
  let info = reader.info().ok_or("stream not opened")?;
  let (codec, width, height) = (info.codec, info.width, info.height);
  let make: PresenterFactory = Box::new(move || make_presenter(codec, width, height, sink));
  Player::open("sol-video-texture", reader, make, clock, audio, Box::new(|| false))
}

// The platform's decoder in buffer mode where ore has one (the choice
// `decoded_layout` follows), the software decoder otherwise.
fn make_presenter(
  codec: VideoCodec,
  width: u32,
  height: u32,
  sink: Box<dyn FrameSink>,
) -> Result<Box<dyn PresenterHost>, StreamError> {
  if ore::video_codec::decoder_supported() {
    let decoder = open_with_retry(|| Decoder::open(codec.into(), width, height, DecodeTarget::Buffers))?;
    return Ok(Box::new(BufferPresenter::new(decoder, sink)));
  }
  software_presenter(codec, width, height, sink)
}

#[cfg(vpx)]
fn software_presenter(
  codec: VideoCodec,
  width: u32,
  height: u32,
  sink: Box<dyn FrameSink>,
) -> Result<Box<dyn PresenterHost>, StreamError> {
  software::make_presenter(codec, width, height, sink)
}

#[cfg(not(vpx))]
fn software_presenter(
  codec: VideoCodec,
  _width: u32,
  _height: u32,
  _sink: Box<dyn FrameSink>,
) -> Result<Box<dyn PresenterHost>, StreamError> {
  Err(StreamError::unsupported(format!(
    "no {} decoder on this platform (no platform decoder, no libvpx)",
    codec.name()
  )))
}

/// The lead a texture presenter releases by: `TEXTURE_LEAD_PERIODS`
/// compositor periods when the sink knows its period, the fallback
/// otherwise.
pub(crate) fn sink_lead_ns(sink: &dyn FrameSink) -> i64 {
  sink.period_ns().map_or(RELEASE_LEAD_NS, |period| period * TEXTURE_LEAD_PERIODS)
}
