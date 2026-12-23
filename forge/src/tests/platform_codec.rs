// The portable half of a platform decoder over a fake codec (the port's
// test double): the feed step looks at the reader before it takes an input
// slot, a refusal says whether a packet waits, a frame larger than its slot
// is skipped, the end goes in; the packing of lent planes against golden
// bytes; the buffer presenter skips a picture it cannot pack, ends on a
// bare end-of-stream output, refuses a second current picture and flushes
// codec and sink; the surface presenter releases at the snapped time,
// takes a bare end as empty and gives a held output back on a flush; a
// codec error fails the step as a decode error; the handover retry makes
// its attempts and stops on a codec the platform does not have, and a
// player publishes the open failure with its kind; and a player runs the
// whole stream through the fake.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use ore::video_codec::{Chroma, CodecError, CodecErrorKind, Plane, Planes};

use crate::source::Source;
use crate::video::plane::SurfaceHost;
use crate::video::platform_codec::{
  feed, open_with_retry, pack, BufferPresenter, PlatformDecoder, PlatformInput, PlatformOutput, DECODER_ATTEMPTS,
};
use crate::video::reader::{Next, Reader};
use crate::video::transport::{Clock, FrameSink, VsyncGrid};
use crate::video::worker::{Feed, Picture, Player, Presenter, PresenterHost};
use crate::video::{Demuxer, ErrorKind, PixelLayout, WebmDemuxer, YuvFrame};

/// How long to wait for the reader or the worker to reach a state.
const PATIENCE: Duration = Duration::from_secs(10);
/// The fixture's frame interval (25 fps) and frame count.
const FRAME_US: i64 = 40_000;
const FIXTURE_FRAMES: usize = 100;
/// Bytes held back from the end of the fixture, so a streamed reader
/// stops short of its last frame and waits.
const HELD_BACK: usize = 100;
/// The display's refresh period and a vsync on it, for the snap.
const PERIOD_NS: i64 = 16_666_667;
const VSYNC_NS: i64 = 1_000_000_000;
/// The size of the picture the fake lends (it decodes nothing).
const FAKE_SIZE: u32 = 2;

// 4 s of ffmpeg testsrc2 160x120 at 25 fps, no audio, a keyframe every
// second: 100 frames, seekable.
fn kf_path() -> String {
  concat!(env!("CARGO_MANIFEST_DIR"), "/src/tests/data/video_kf.webm").to_string()
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
  m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn open_reader(spec: &str) -> Reader {
  let source = Source::parse(spec).expect("a path or URL");
  let (reader, opened) = Reader::open(Box::new(move || source.open("forge-test", None)));
  opened.blocking_recv().expect("the reader answers the open").expect("open");
  reader
}

fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
  let deadline = Instant::now() + PATIENCE;
  while !done() {
    assert!(Instant::now() < deadline, "timed out waiting for {what}");
    thread::sleep(Duration::from_millis(1));
  }
}

// Take video packets until the reader's end.
fn drain_to_end(reader: &Reader) {
  let deadline = Instant::now() + PATIENCE;
  loop {
    assert!(Instant::now() < deadline, "the reader never ended");
    match reader.next_video() {
      Next::Packet(_) => {}
      Next::End => return,
      Next::Waiting => thread::sleep(Duration::from_millis(1)),
    }
  }
}

// Take exactly `count` video packets, each as it arrives.
fn take(reader: &Reader, count: usize) {
  for k in 0..count {
    let deadline = Instant::now() + PATIENCE;
    loop {
      assert!(Instant::now() < deadline, "packet {k} of {count} never came");
      match reader.next_video() {
        Next::Packet(_) => break,
        Next::End => panic!("the reader ended at packet {k} of {count}"),
        Next::Waiting => thread::sleep(Duration::from_millis(1)),
      }
    }
  }
}

/// One output the fake hands out: its pts, the end-of-stream flag, and its
/// picture (none for a bare end, or a buffer that cannot be read).
#[derive(Clone)]
struct Spec {
  pts_us: i64,
  eos: bool,
  picture: Pic,
}

#[derive(Clone)]
enum Pic {
  None,
  // A FAKE_SIZE square NV12 picture, every luma byte `fill`.
  Nv12 { fill: u8 },
  Broken,
}

/// What the fake codec holds and saw.
#[derive(Default)]
struct Codec {
  // Free input slots, and the bytes each takes.
  slots: usize,
  capacity: usize,
  // A queued frame comes back as an output (a codec that decodes each
  // frame into one picture), and the end as a bare end-of-stream output.
  echo: bool,
  taken: usize,
  queued: Vec<(i64, usize)>,
  ends: usize,
  outputs: VecDeque<Spec>,
  released: Vec<(i64, i64)>,
  discarded: Vec<i64>,
  dropped: Vec<i64>,
  flushes: usize,
  // Every input and output call fails with this, when set.
  fail: Option<String>,
}

struct FakeDecoder(Arc<Mutex<Codec>>);

struct FakeInput<'d>(&'d FakeDecoder);

struct FakeOutput<'d> {
  decoder: &'d FakeDecoder,
  // The output until it is released, discarded or dropped.
  spec: Option<Spec>,
  // The lent picture's bytes: luma, then chroma.
  y: Vec<u8>,
  uv: Vec<u8>,
}

impl PlatformDecoder for FakeDecoder {
  type Input<'d> = FakeInput<'d>;
  type Output<'d> = FakeOutput<'d>;

  fn input(&self, _wait: Duration) -> Result<Option<FakeInput<'_>>, String> {
    let mut codec = lock(&self.0);
    if let Some(e) = &codec.fail {
      return Err(e.clone());
    }
    if codec.slots == 0 {
      return Ok(None);
    }
    codec.slots -= 1;
    codec.taken += 1;
    Ok(Some(FakeInput(self)))
  }

  fn output(&self, wait: Duration) -> Result<Option<FakeOutput<'_>>, String> {
    if let Some(e) = &lock(&self.0).fail {
      return Err(e.clone());
    }
    let spec = lock(&self.0).outputs.pop_front();
    let Some(spec) = spec else {
      // Pace the caller the way a codec's output wait does.
      thread::sleep(wait);
      return Ok(None);
    };
    let (y, uv) = match spec.picture {
      Pic::Nv12 { fill } => {
        let luma = (FAKE_SIZE * FAKE_SIZE) as usize;
        (vec![fill; luma], vec![fill.wrapping_add(1); luma / 2])
      }
      Pic::None | Pic::Broken => (Vec::new(), Vec::new()),
    };
    Ok(Some(FakeOutput { decoder: self, spec: Some(spec), y, uv }))
  }

  fn flush(&self) -> Result<(), String> {
    let mut codec = lock(&self.0);
    codec.outputs.clear();
    codec.flushes += 1;
    Ok(())
  }
}

impl PlatformInput for FakeInput<'_> {
  fn capacity(&self) -> usize {
    lock(&self.0 .0).capacity
  }

  fn queue(self, data: &[u8], pts_us: i64) -> Result<(), String> {
    let mut codec = lock(&self.0 .0);
    if data.len() > codec.capacity {
      return Err("input buffer too small".to_string());
    }
    codec.queued.push((pts_us, data.len()));
    if codec.echo {
      codec.outputs.push_back(Spec { pts_us, eos: false, picture: Pic::Nv12 { fill: 0 } });
      codec.slots += 1;
    }
    Ok(())
  }

  fn end(self) -> Result<(), String> {
    let mut codec = lock(&self.0 .0);
    codec.ends += 1;
    if codec.echo {
      let pts_us = codec.queued.last().map_or(0, |&(pts, _)| pts);
      codec.outputs.push_back(Spec { pts_us, eos: true, picture: Pic::None });
    }
    Ok(())
  }
}

impl FakeOutput<'_> {
  fn spec(&self) -> &Spec {
    self.spec.as_ref().expect("an output holds its spec until it is given back")
  }
}

impl PlatformOutput for FakeOutput<'_> {
  fn pts_us(&self) -> i64 {
    self.spec().pts_us
  }

  fn end_of_stream(&self) -> bool {
    self.spec().eos
  }

  fn has_picture(&self) -> bool {
    !matches!(self.spec().picture, Pic::None)
  }

  fn planes(&self) -> Result<Planes<'_>, String> {
    match self.spec().picture {
      Pic::Nv12 { .. } => Ok(Planes {
        width: FAKE_SIZE,
        height: FAKE_SIZE,
        y: Plane { data: &self.y, stride: FAKE_SIZE as usize },
        chroma: Chroma::Interleaved(Plane { data: &self.uv, stride: FAKE_SIZE as usize }),
      }),
      Pic::None | Pic::Broken => Err("output buffer too small: 0 < 6".to_string()),
    }
  }

  fn release_at(mut self, at_ns: i64) -> Result<(), String> {
    let spec = self.spec.take().expect("an output is released once");
    lock(&self.decoder.0).released.push((spec.pts_us, at_ns));
    Ok(())
  }

  fn discard(mut self) -> Result<(), String> {
    let spec = self.spec.take().expect("an output is given back once");
    lock(&self.decoder.0).discarded.push(spec.pts_us);
    Ok(())
  }
}

impl Drop for FakeOutput<'_> {
  fn drop(&mut self) {
    if let Some(spec) = self.spec.take() {
      lock(&self.decoder.0).dropped.push(spec.pts_us);
    }
  }
}

fn fake(codec: Codec) -> (FakeDecoder, Arc<Mutex<Codec>>) {
  let state = Arc::new(Mutex::new(codec));
  (FakeDecoder(state.clone()), state)
}

/// What the frame sink saw.
#[derive(Default)]
struct SinkLog {
  pushed: Vec<(i64, i64)>,
  ended: usize,
  flushed: usize,
}

struct StubSink(Arc<Mutex<SinkLog>>);

impl FrameSink for StubSink {
  fn push(&mut self, frame: YuvFrame, due_ns: i64) {
    assert_eq!(frame.layout, PixelLayout::Nv12);
    lock(&self.0).pushed.push((frame.pts_us, due_ns));
  }
  fn shown_pts_us(&self) -> Option<i64> {
    lock(&self.0).pushed.last().map(|&(pts, _)| pts)
  }
  fn set_playing(&mut self, _playing: bool) {}
  fn period_ns(&self) -> Option<i64> {
    None
  }
  fn end(&mut self) {
    lock(&self.0).ended += 1;
  }
  fn flush(&mut self) {
    lock(&self.0).flushed += 1;
  }
}

fn buffer_presenter(codec: Codec) -> (BufferPresenter<FakeDecoder>, Arc<Mutex<Codec>>, Arc<Mutex<SinkLog>>) {
  let (decoder, state) = fake(codec);
  let log = Arc::new(Mutex::new(SinkLog::default()));
  (BufferPresenter::new(decoder, Box::new(StubSink(log.clone()))), state, log)
}

// A reader over the fixture streamed short of its end, the source still
// open: it delivers the frames the bytes hold whole and then waits. Also
// how many those are, counted by the demuxer over the same bytes as a
// finished file, so the test takes exactly that many and waits on no
// clock.
fn waiting_reader() -> (Reader, crate::stream::ChunkSender, usize) {
  let mut data = std::fs::read(kf_path()).expect("read the fixture");
  data.truncate(data.len() - HELD_BACK);
  let facts = crate::source::Facts { len: None, seekable: false };
  let mut demux = WebmDemuxer::open(Box::new(std::io::Cursor::new(data.clone())), facts).expect("open the bytes");
  let mut whole = 0;
  while let Ok(Some(_)) = demux.next_video() {
    whole += 1;
  }
  assert!(whole > 0 && whole < FIXTURE_FRAMES, "the cut falls inside the stream ({whole} frames)");
  let (sender, stream) = crate::stream::channel(1);
  assert!(sender.try_send(data).is_ok(), "the channel takes the bytes");
  let (reader, opened) = Reader::open(Box::new(move || crate::source::from_stream(stream)));
  opened.blocking_recv().expect("the reader answers the open").expect("open");
  (reader, sender, whole)
}

#[test]
fn the_feed_step_looks_at_the_reader_before_it_takes_a_slot() {
  let (reader, _source, whole) = waiting_reader();
  take(&reader, whole);
  let (decoder, state) = fake(Codec { slots: 1, capacity: usize::MAX, ..Codec::default() });
  assert_eq!(feed(&decoder, &reader).expect("feed"), Feed::Waiting);
  assert_eq!(lock(&state).taken, 0, "no slot is taken with nothing to put in it");
}

#[test]
fn a_refused_feed_says_whether_a_packet_waits_and_leaves_it_in_the_reader() {
  let reader = open_reader(&kf_path());
  wait_for("the first packet", || matches!(reader.video_ready(), Next::Packet(())));
  let (decoder, state) = fake(Codec { slots: 0, capacity: usize::MAX, ..Codec::default() });
  assert_eq!(feed(&decoder, &reader).expect("feed"), Feed::Refused { packet_waiting: true });
  lock(&state).slots = 1;
  assert_eq!(feed(&decoder, &reader).expect("feed"), Feed::Took);
  assert_eq!(lock(&state).queued[0].0, 0, "the first frame waited in the reader");

  drain_to_end(&reader);
  lock(&state).slots = 0;
  assert_eq!(feed(&decoder, &reader).expect("feed"), Feed::Refused { packet_waiting: false });
}

#[test]
fn a_frame_larger_than_its_slot_is_skipped_and_the_next_goes_in() {
  let mut demux = WebmDemuxer::open_path(&kf_path()).expect("open the fixture");
  let first = demux.next_video().expect("read").expect("the keyframe");
  let second = demux.next_video().expect("read").expect("a delta frame");
  assert!(first.data.len() > second.data.len(), "the keyframe is the larger");
  let reader = open_reader(&kf_path());
  wait_for("the first packet", || matches!(reader.video_ready(), Next::Packet(())));
  let (decoder, state) = fake(Codec { slots: 1, capacity: second.data.len(), ..Codec::default() });
  assert_eq!(feed(&decoder, &reader).expect("feed"), Feed::Took);
  assert_eq!(lock(&state).queued, vec![(FRAME_US, second.data.len())]);
}

#[test]
fn the_end_goes_in_once_the_reader_has_ended() {
  let reader = open_reader(&kf_path());
  drain_to_end(&reader);
  let (decoder, state) = fake(Codec { slots: 1, capacity: usize::MAX, ..Codec::default() });
  assert_eq!(feed(&decoder, &reader).expect("feed"), Feed::End);
  let codec = lock(&state);
  assert_eq!((codec.ends, codec.taken), (1, 1));
  assert!(codec.queued.is_empty());
}

#[test]
fn interleaved_planes_pack_row_by_row_past_the_stride() {
  // 2x2 at a stride of 4: the padding columns stay behind.
  let y = [1, 2, 0, 0, 3, 4];
  let uv = [5, 6];
  let planes = Planes {
    width: 2,
    height: 2,
    y: Plane { data: &y, stride: 4 },
    chroma: Chroma::Interleaved(Plane { data: &uv, stride: 4 }),
  };
  let frame = pack(&planes, 7).expect("pack");
  assert_eq!((frame.pts_us, frame.width, frame.height, frame.layout), (7, 2, 2, PixelLayout::Nv12));
  assert_eq!(frame.data, vec![1, 2, 3, 4, 5, 6]);
}

#[test]
fn planar_planes_of_an_odd_size_pack_with_the_chroma_interleaved() {
  // 3x3: chroma 2x2 rounded up, U and V at a stride of 3.
  let y = [1, 2, 3, 0, 4, 5, 6, 0, 7, 8, 9];
  let u = [10, 11, 0, 12, 13];
  let v = [20, 21, 0, 22, 23];
  let planes = Planes {
    width: 3,
    height: 3,
    y: Plane { data: &y, stride: 4 },
    chroma: Chroma::Planar { u: Plane { data: &u, stride: 3 }, v: Plane { data: &v, stride: 3 } },
  };
  let frame = pack(&planes, 0).expect("pack");
  assert_eq!(frame.data, vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 20, 11, 21, 12, 22, 13, 23]);
  assert_eq!(frame.data.len(), PixelLayout::Nv12.frame_size(3, 3));
}

#[test]
fn a_plane_short_of_its_rows_fails_the_pack() {
  let y = [1, 2, 3];
  let uv = [5, 6];
  let planes = Planes {
    width: 2,
    height: 2,
    y: Plane { data: &y, stride: 2 },
    chroma: Chroma::Interleaved(Plane { data: &uv, stride: 2 }),
  };
  let e = pack(&planes, 0).err().expect("a luma plane one byte short");
  assert_eq!(e, "the luma plane is too small: 3 < 4");
}

#[test]
fn a_picture_that_cannot_be_read_is_skipped_and_the_stream_goes_on() {
  let outputs = VecDeque::from([
    Spec { pts_us: 0, eos: false, picture: Pic::Broken },
    Spec { pts_us: FRAME_US, eos: false, picture: Pic::Nv12 { fill: 9 } },
  ]);
  let (mut presenter, state, log) = buffer_presenter(Codec { outputs, ..Codec::default() });
  let picture = presenter.next(Duration::ZERO).expect("next").expect("a picture");
  assert_eq!(picture, Picture { pts_us: FRAME_US, eos: false, empty: false });
  assert_eq!(lock(&state).discarded, vec![0, FRAME_US], "both buffers went back to the codec");
  presenter.release_at(5).expect("release");
  assert_eq!(lock(&log).pushed, vec![(FRAME_US, 5)]);
}

#[test]
fn a_bare_end_of_stream_output_ends_the_sink_with_no_frame() {
  let outputs = VecDeque::from([Spec { pts_us: 2 * FRAME_US, eos: true, picture: Pic::None }]);
  let (mut presenter, state, log) = buffer_presenter(Codec { outputs, ..Codec::default() });
  let picture = presenter.next(Duration::ZERO).expect("next").expect("the end");
  assert_eq!(picture, Picture { pts_us: 2 * FRAME_US, eos: true, empty: true });
  presenter.discard().expect("discard");
  let log = lock(&log);
  assert_eq!((log.pushed.len(), log.ended), (0, 1));
  assert_eq!(lock(&state).discarded, vec![2 * FRAME_US]);
}

#[test]
fn a_second_picture_is_refused_while_one_is_current() {
  let outputs = VecDeque::from([
    Spec { pts_us: 0, eos: false, picture: Pic::Nv12 { fill: 1 } },
    Spec { pts_us: FRAME_US, eos: false, picture: Pic::Nv12 { fill: 2 } },
  ]);
  let (mut presenter, _state, _log) = buffer_presenter(Codec { outputs, ..Codec::default() });
  presenter.next(Duration::ZERO).expect("next").expect("a picture");
  let e = presenter.next(Duration::ZERO).expect_err("one picture at a time");
  assert_eq!(e.message, "a picture is already current");
}

#[test]
fn the_surface_presenter_releases_at_the_snapped_time_and_a_flush_gives_the_held_output_back() {
  let outputs = VecDeque::from([
    Spec { pts_us: 0, eos: false, picture: Pic::Nv12 { fill: 1 } },
    Spec { pts_us: FRAME_US, eos: false, picture: Pic::Nv12 { fill: 2 } },
  ]);
  let (decoder, state) = fake(Codec { outputs, ..Codec::default() });
  let vsync = VsyncGrid { period_ns: PERIOD_NS, sample_ns: Box::new(|| Some(VSYNC_NS)) };
  let grid = VsyncGrid { period_ns: PERIOD_NS, sample_ns: Box::new(|| Some(VSYNC_NS)) };
  let mut host = SurfaceHost { decoder, vsync: Some(vsync) };
  let mut presenter = host.presenter();
  assert_eq!(presenter.lead_ns(), grid.lead_ns());

  let picture = presenter.next(Duration::ZERO).expect("next").expect("a picture");
  assert_eq!(picture, Picture { pts_us: 0, eos: false, empty: false });
  let due_ns = VSYNC_NS + 3 * PERIOD_NS + PERIOD_NS / 3;
  let release_ns = presenter.snap(due_ns);
  assert_eq!(release_ns, grid.snap(due_ns));
  assert_ne!(release_ns, due_ns, "the grid moves the release");
  presenter.release_at(release_ns).expect("release");
  assert_eq!(lock(&state).released, vec![(0, release_ns)]);

  presenter.next(Duration::ZERO).expect("next").expect("a picture");
  presenter.flush().expect("flush");
  let codec = lock(&state);
  assert_eq!(codec.dropped, vec![FRAME_US], "the held output went back unshown");
  assert_eq!(codec.flushes, 1);
}

#[test]
fn a_player_over_the_fake_pushes_every_frame_and_the_end() {
  let (decoder, state) = fake(Codec { slots: 1, capacity: usize::MAX, echo: true, ..Codec::default() });
  let log = Arc::new(Mutex::new(SinkLog::default()));
  let sink = Box::new(StubSink(log.clone()));
  let make = Box::new(move || Ok(Box::new(BufferPresenter::new(decoder, sink)) as Box<dyn PresenterHost>));
  let at = Arc::new(AtomicI64::new(0));
  let clock = Clock { now_ns: Box::new(move || at.load(Ordering::Relaxed)), stepped: true };
  let player =
    Player::open("sol-video-test", open_reader(&kf_path()), make, clock, None, Box::new(|| false)).expect("open");
  player.play();
  wait_for("the stream to finish", || player.finished());
  let log = lock(&log);
  assert_eq!(log.pushed.len(), FIXTURE_FRAMES);
  for (k, &(pts, _)) in log.pushed.iter().enumerate() {
    assert_eq!(pts, k as i64 * FRAME_US);
  }
  assert_eq!(log.ended, 1, "the end follows the last frame");
  assert_eq!(lock(&state).ends, 1);
  assert!(player.error().is_none());
}

fn failed(message: &str) -> CodecError {
  CodecError { kind: CodecErrorKind::Failed, message: message.to_string() }
}

#[test]
fn the_handover_retry_makes_its_attempts_and_says_so() {
  let mut attempts = 0;
  let e = open_with_retry::<()>(|| {
    attempts += 1;
    Err(failed("configure video/x-vnd.on2.vp9 decoder: ErrorInsufficientResource"))
  })
  .expect_err("every attempt fails");
  assert_eq!(attempts, DECODER_ATTEMPTS);
  assert_eq!(e.kind, ErrorKind::Decode);
  assert_eq!(
    e.message,
    format!("configure video/x-vnd.on2.vp9 decoder: ErrorInsufficientResource (after {DECODER_ATTEMPTS} attempts)")
  );

  let mut attempts = 0;
  let opened = open_with_retry(|| {
    attempts += 1;
    if attempts < 3 {
      Err(failed("both instances taken"))
    } else {
      Ok(attempts)
    }
  });
  assert_eq!(opened.expect("the third attempt opens"), 3, "the first attempt that opens ends the retry");
}

// No decoder of the kind on the platform is no handover: one attempt, and
// ore's message as it is.
#[test]
fn an_unsupported_codec_ends_the_retry_at_once() {
  let mut attempts = 0;
  let e = open_with_retry::<()>(|| {
    attempts += 1;
    Err(CodecError {
      kind: CodecErrorKind::Unsupported,
      message: "no video/x-vnd.on2.vp9 decoder on this device".into(),
    })
  })
  .expect_err("no such decoder");
  assert_eq!(attempts, 1);
  assert_eq!((e.kind, e.message.as_str()), (ErrorKind::Unsupported, "no video/x-vnd.on2.vp9 decoder on this device"));
}

// A player whose decoder does not open, built the way both decoder open
// sites build theirs (texture.rs: a buffer presenter; plane.rs: a surface
// host), with the fake standing in for ore's decoder.
fn unopened_player(error: CodecError, surface: bool) -> Player {
  let log = Arc::new(Mutex::new(SinkLog::default()));
  let sink = Box::new(StubSink(log));
  let make = Box::new(move || {
    let decoder: FakeDecoder = open_with_retry(|| Err(error.clone()))?;
    let host: Box<dyn PresenterHost> = if surface {
      Box::new(SurfaceHost { decoder, vsync: None })
    } else {
      Box::new(BufferPresenter::new(decoder, sink))
    };
    Ok(host)
  });
  Player::open("sol-video-test", open_reader(&kf_path()), make, Clock::monotonic(), None, Box::new(|| false))
    .expect("open player")
}

#[test]
fn a_missing_decoder_is_published_as_unsupported_and_a_failed_one_as_decode() {
  let missing =
    CodecError { kind: CodecErrorKind::Unsupported, message: "no video/x-vnd.on2.vp8 decoder on this device".into() };
  for surface in [false, true] {
    let player = unopened_player(missing.clone(), surface);
    wait_for("the failure", || player.finished());
    let error = player.error().expect("the reason is published");
    assert_eq!((error.kind, error.message.as_str()), (ErrorKind::Unsupported, missing.message.as_str()));

    let player = unopened_player(failed("start video/x-vnd.on2.vp8 decoder: ErrorUnknown"), surface);
    wait_for("the failure", || player.finished());
    let error = player.error().expect("the reason is published");
    assert_eq!(error.kind, ErrorKind::Decode);
    assert!(error.message.ends_with(&format!("(after {DECODER_ATTEMPTS} attempts)")), "{error}");
  }
}

#[test]
fn a_buffer_flush_drops_the_current_picture_and_flushes_codec_and_sink() {
  let outputs = VecDeque::from([
    Spec { pts_us: 0, eos: false, picture: Pic::Nv12 { fill: 1 } },
    Spec { pts_us: FRAME_US, eos: false, picture: Pic::Nv12 { fill: 2 } },
  ]);
  let (mut presenter, state, log) = buffer_presenter(Codec { outputs, ..Codec::default() });
  presenter.next(Duration::ZERO).expect("next").expect("a picture");
  presenter.flush().expect("flush");
  assert_eq!((lock(&state).flushes, lock(&log).flushed), (1, 1));
  assert!(lock(&state).outputs.is_empty(), "the codec forgot what it held");
  assert!(presenter.release_at(0).is_err(), "no picture is current after a flush");
  lock(&state).outputs.push_back(Spec { pts_us: 2 * FRAME_US, eos: false, picture: Pic::Nv12 { fill: 3 } });
  let picture = presenter.next(Duration::ZERO).expect("next").expect("a picture after the flush");
  assert_eq!(picture.pts_us, 2 * FRAME_US);
  assert!(lock(&log).pushed.is_empty(), "the flushed picture never reached the sink");
}

#[test]
fn the_surface_presenter_takes_a_bare_end_of_stream_output_as_empty() {
  let outputs = VecDeque::from([Spec { pts_us: FRAME_US, eos: true, picture: Pic::None }]);
  let (decoder, state) = fake(Codec { outputs, ..Codec::default() });
  let mut host = SurfaceHost { decoder, vsync: None };
  let mut presenter = host.presenter();
  let picture = presenter.next(Duration::ZERO).expect("next").expect("the end");
  assert_eq!(picture, Picture { pts_us: FRAME_US, eos: true, empty: true });
  presenter.discard().expect("discard");
  let codec = lock(&state);
  assert_eq!(codec.discarded, vec![FRAME_US]);
  assert!(codec.released.is_empty() && codec.dropped.is_empty());
}

#[test]
fn a_decoder_error_fails_the_step_as_a_decode_error() {
  let failure = "dequeue output: MediaCodecError(ErrorUnknown)".to_string();
  let (mut presenter, _state, _log) = buffer_presenter(Codec { fail: Some(failure.clone()), ..Codec::default() });
  let e = presenter.next(Duration::ZERO).expect_err("the output call fails");
  assert_eq!((e.kind, e.message.as_str()), (ErrorKind::Decode, failure.as_str()));

  let reader = open_reader(&kf_path());
  wait_for("the first packet", || matches!(reader.video_ready(), Next::Packet(())));
  let (decoder, _state) = fake(Codec { slots: 1, fail: Some("dequeue input: gone".to_string()), ..Codec::default() });
  let e = feed(&decoder, &reader).expect_err("the input call fails");
  assert_eq!((e.kind, e.message.as_str()), (ErrorKind::Decode, "dequeue input: gone"));
}
