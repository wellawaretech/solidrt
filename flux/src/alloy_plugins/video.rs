//! JS bindings for video playback: a thin marshaling layer over
//! forge::video (the reader, the decoders, the playback worker) and alloy
//! (the YUV texture's frame latch, the PCM sink, the Android video plane).
//! There is NO video primitive: `open()` resolves to a player handle whose
//! `texture` id is displayed with `<texture>`/`<d-texture>`, and a richer
//! Video component composes in a higher layer.
//!
//! Two players, chosen at open (`present`): the TEXTURE player, whose
//! decoded frames the worker pushes into alloy's YUV texture latch with the
//! time each is due on alloy's clock, and on Android the PLANE player -
//! decoder output on its own surface beneath a translucent UI, composited
//! by the platform (okf/done/android-video-punch-through.md). Neither runs
//! anything on the JS thread or in the frame loop: demux, decode, the
//! clock, frame selection and audio are the worker's, and the raster thread
//! latches the texture player's due frame at each frame's presentation
//! deadline (okf/done/video-texture-off-frame-loop.md). This module joins
//! the pieces: a plane open creates the plane and hands it to the player,
//! whose worker owns it from then on and drops it after the codec has
//! released the surface; a texture open creates the texture and hands the
//! worker a sink on its latch. Close sends the worker its close and
//! returns; nothing joins. The next plane open awaits the closing workers'
//! exits before it creates its own plane, so the platform's one-plane check
//! holds, and the engine's teardown hands every worker still exiting to the
//! host, which awaits them before the next engine exists (a plane open
//! there must find no plane and none being released).
//!
//! Both players stream: the source (a path, an http(s) URL, a `file()`) is
//! read by forge's reader thread, and `open` is asynchronous - the header
//! comes off the JS thread, and the promise settles when the player exists,
//! the open fails, the `signal` aborts or `OPEN_TIMEOUT_MS` passes.
//! Failures, at open and mid-stream, are `VideoError`s with a `kind` the
//! app keys on (okf/done/video-streaming.md).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use forge::source::{Limits, Source};
use forge::stream::ByteStream;
use forge::video::reader::{Live, Opener, Reader};
use forge::video::transport::Shared;
use forge::video::{
  AudioOutput, ErrorKind, MediaInfo, PixelLayout, Player, StreamError, YuvFrame, AUDIO_OUTPUT_LATENCY_US,
};
use rquickjs::module::{Declarations, Exports, ModuleDef};
use rquickjs::promise::Promise;
use rquickjs::{Class, Ctx, Exception, Function, JsLifetime, Object, Value};

use super::audio::mixer;
use crate::plugins::marshal::{bool_opt, define_field, OptArg};
use crate::plugins::seekable::{SeekableOpener, SeekableSource};
use crate::standards_plugins::abort::AbortSignal;
use crate::standards_plugins::body::{drive_async_iterable, is_async_iterable};

// How long an open may wait for the source to answer with the header and
// the first keyframe before it rejects (kind "network"): a server that
// never answers must not hold an app's open forever. Generous, since the
// reader reconnects through short outages itself.
const OPEN_TIMEOUT_MS: u64 = 15_000;
// Chunks a JS stream source may run ahead of the reader thread: the pump
// on the JS thread waits for room past this, so a stream that delivers
// faster than the demuxer reads holds only this much in the hop.
const STREAM_SOURCE_CHUNKS: usize = 32;
const US_PER_S: f64 = 1_000_000.0;

/// One open player: the worker's handle, its audio sink (a registry id,
/// destroyed at close; the worker's handle on it outlives the entry),
/// whether that sink is held silent, and how it presents.
struct Entry {
  player: Player,
  sink: Option<u64>,
  // Headless playback: the sink plays in real time while the stepped clock
  // runs the frames, so its sound would be out of step. It is held at gain
  // 0 (still fed and clocked) and `setGain` leaves it there, until a
  // capture that records sound exists.
  silenced: bool,
  kind: Kind,
}

enum Kind {
  /// The YUV texture the frames land in (borrowed: freed by close, never
  /// by the app) and a handle on its latch, what `currentTime` reads and
  /// `play` wakes.
  Texture { texture: u64, frames: alloy::YuvFrameSink },
  /// The platform's plane; owned by the worker from open to its exit.
  #[cfg(target_os = "android")]
  Plane,
}

// The mixer's cross-thread PCM sink handle under video's audio sink
// contract: pure forwarding between the two forge modules.
struct SinkAdapter(forge::audio::mixer::PcmSinkHandle);

impl forge::video::AudioSink for SinkAdapter {
  fn push(&mut self, samples: &[f32]) -> Result<(), String> {
    self.0.push(samples)
  }
  fn closed(&self) -> bool {
    self.0.closed()
  }
  fn queued_us(&self) -> i64 {
    self.0.queued_us()
  }
  fn position_us(&self) -> i64 {
    self.0.position_us()
  }
  fn set_paused(&mut self, paused: bool) {
    self.0.set_paused(paused)
  }
  fn clear(&mut self) {
    self.0.clear()
  }
  fn end(&mut self) {
    self.0.end()
  }
}

// alloy's YUV latch handle under forge's frame sink contract: the same
// forwarding for the picture.
struct FrameSinkAdapter(alloy::YuvFrameSink);

impl forge::video::FrameSink for FrameSinkAdapter {
  fn push(&mut self, frame: YuvFrame, due_ns: i64) {
    if let Err(e) = self.0.push(frame.data, frame.pts_us, due_ns) {
      log::warn!("[video] {e}");
    }
  }
  fn shown_pts_us(&self) -> Option<i64> {
    self.0.shown_pts_us()
  }
  fn set_playing(&mut self, playing: bool) {
    self.0.set_playing(playing)
  }
  fn period_ns(&self) -> Option<i64> {
    self.0.period_ns()
  }
  fn end(&mut self) {
    self.0.end()
  }
  fn flush(&mut self) {
    self.0.flush()
  }
}

// A paused sink for the stream's audio track and the worker's handle on it
// under forge's contract, with the app's output delay, None when the stream has no audio or no output
// device could be opened (the video then plays silent rather than
// failing). A `silenced` sink starts at gain 0 (see `Entry::silenced`).
fn open_sink(info: &MediaInfo, bus: Option<&str>, delay_us: i64, silenced: bool) -> (Option<u64>, Option<AudioOutput>) {
  let Some(audio) = info.audio.as_ref() else {
    return (None, None);
  };
  let sink = match mixer().create_pcm_sink(audio.sample_rate, audio.channels, bus) {
    Ok(sink) => sink,
    Err(e) => {
      log::warn!("[video] no audio sink, playing silent: {e}");
      return (None, None);
    }
  };
  if let Err(e) = mixer().set_pcm_sink_paused(sink, true) {
    log::warn!("[video] {e}");
  }
  if silenced {
    if let Err(e) = mixer().set_pcm_sink_gain(sink, 0.0, 0.0) {
      log::warn!("[video] {e}");
    }
  }
  match mixer().pcm_sink_handle(sink) {
    Ok(handle) => (Some(sink), Some(AudioOutput { sink: Box::new(SinkAdapter(handle)), delay_us })),
    Err(e) => {
      log::warn!("[video] no audio sink handle, playing silent: {e}");
      mixer().destroy_pcm_sink(sink);
      (None, None)
    }
  }
}

struct Inner {
  // The shared host handles; alloy also takes the teardown release in Drop.
  gui: Rc<super::Gui>,
  players: RefCell<HashMap<u64, Entry>>,
  // A plane open in flight holds the platform's one plane slot too, so two
  // concurrent opens cannot both pass.
  #[cfg(target_os = "android")]
  plane_pending: Cell<bool>,
  // Closed players whose workers are still releasing what they held (the
  // codec; a plane's surface), pruned as they exit. A plane open awaits
  // them before creating its plane, so the old view's removal is posted
  // before the new one's creation and the platform's one-plane check
  // holds; the engine's teardown hands them to the host.
  closing: RefCell<Vec<Arc<Shared>>>,
  next_id: Cell<u64>,
}

impl Drop for Inner {
  // Engine teardown: release what the players hold in alloy and send each
  // worker its close; the workers' exits go to the host, which awaits them
  // before the next engine is built (nothing waits here, on the JS thread).
  fn drop(&mut self) {
    let closing = self.closing.get_mut();
    for (_, entry) in self.players.borrow_mut().drain() {
      closing.push(close_entry(&self.gui, entry));
    }
    for shared in closing.drain(..) {
      if !shared.has_exited() {
        self.gui.teardown.defer(async move { shared.exited().await });
      }
    }
  }
}

// Tear an entry down: the player (its close), the texture's borrow (its
// latch closes with it, so a worker still pushing hits a no-op), then the
// sink's registry entry. Returns the worker's state, for a plane's
// successor to await its exit.
fn close_entry(gui: &super::Gui, entry: Entry) -> Arc<Shared> {
  let Entry { player, sink, kind, .. } = entry;
  let shared = player.shared();
  drop(player);
  match kind {
    Kind::Texture { texture, .. } => gui.alloy.release_borrowed(texture),
    #[cfg(target_os = "android")]
    Kind::Plane => {}
  }
  if let Some(sink) = sink {
    mixer().destroy_pcm_sink(sink);
  }
  shared
}

#[derive(Clone, JsLifetime)]
struct VideoPluginState(#[qjs(skip_trace)] Rc<Inner>);

/// Store the video plugin state in userdata. Runs at engine init, before any
/// module import; the `flux:video` module surface reads it in `evaluate`.
pub(crate) fn store_state(ctx: &Ctx<'_>) {
  ctx
    .store_userdata(VideoPluginState(Rc::new(Inner {
      gui: super::gui(ctx),
      players: RefCell::new(HashMap::new()),
      #[cfg(target_os = "android")]
      plane_pending: Cell::new(false),
      closing: RefCell::new(Vec::new()),
      next_id: Cell::new(0),
    })))
    .expect("store video state");
}

fn state(ctx: &Ctx<'_>) -> VideoPluginState {
  ctx.userdata::<VideoPluginState>().expect("video state").clone()
}

/// The `flux:video` module: `open(source, options?)` resolves to a bound
/// player object (`{ texture, width, height, duration, hasAudio, seekable,
/// play, pause, seek, playing, currentTime, finished, buffering, error,
/// failed, close }`; a plane player has no `texture`), so the raw handle
/// never leaves Rust.
pub struct VideoModule;

impl ModuleDef for VideoModule {
  fn declare<'js>(decl: &Declarations<'js>) -> rquickjs::Result<()> {
    decl.declare("open")?;
    #[cfg(feature = "video-encode")]
    decl.declare("record")?;
    Ok(())
  }

  fn evaluate<'js>(ctx: &Ctx<'js>, exports: &Exports<'js>) -> rquickjs::Result<()> {
    exports.export("open", Function::new(ctx.clone(), open_impl)?)?;
    #[cfg(feature = "video-encode")]
    {
      exports.export("record", Function::new(ctx.clone(), super::record::record_impl)?)?;
      // The "video-encode" fact settles when the module loads, not at
      // engine init: an app that never imports flux:video pays nothing.
      forge::video::probe_availability();
    }
    Ok(())
  }
}

/// How a player presents, from the `present` option: through its texture
/// (default) or on the platform's video plane.
enum Present {
  Texture,
  Plane { fit: PlaneFit },
}

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
enum PlaneFit {
  Contain,
  Cover,
}

fn read_present(ctx: &Ctx<'_>, options: &OptArg<Object<'_>>) -> rquickjs::Result<Present> {
  let Some(opts) = options.0.as_ref() else {
    return Ok(Present::Texture);
  };
  let present = opts.get::<_, Option<String>>("present")?;
  match present.as_deref() {
    None | Some("texture") => Ok(Present::Texture),
    Some("plane") => {
      let fit = match opts.get::<_, Option<String>>("fit")?.as_deref() {
        None | Some("contain") => PlaneFit::Contain,
        Some("cover") => PlaneFit::Cover,
        Some(other) => {
          return Err(Exception::throw_type(
            ctx,
            &format!("openVideo: fit must be \"contain\" or \"cover\", got \"{other}\""),
          ))
        }
      };
      Ok(Present::Plane { fit })
    }
    Some(other) => {
      Err(Exception::throw_type(ctx, &format!("openVideo: present must be \"texture\" or \"plane\", got \"{other}\"")))
    }
  }
}

/// The `{ bus? }` option: the audio bus the player's sound plays on.
fn read_bus(ctx: &Ctx<'_>, options: &OptArg<Object<'_>>) -> rquickjs::Result<Option<String>> {
  let Some(opts) = options.0.as_ref() else { return Ok(None) };
  let bus = opts.get::<_, Option<String>>("bus")?;
  if bus.as_deref().is_some_and(|b| b.is_empty() || b.contains('\0')) {
    return Err(Exception::throw_type(ctx, "openVideo: bus must be a non-empty string"));
  }
  Ok(bus)
}

/// What `open` was given: a path or URL under the one source rule, a
/// `file()` object's own opener (a packed asset reads out of the exe), or
/// a JS `ReadableStream` of bytes (a p2p or socket stream's `readable`, a
/// fetch body), pumped from the JS thread into the reader's byte stream.
enum MediaSource<'js> {
  Spec(Source),
  File(SeekableOpener),
  Stream(Object<'js>),
}

impl<'js> MediaSource<'js> {
  /// A name for the texture label.
  fn label(&self) -> String {
    match self {
      MediaSource::Spec(Source::Path(path)) | MediaSource::Spec(Source::Http(path)) => path.clone(),
      MediaSource::File(_) => "file".to_string(),
      MediaSource::Stream(_) => "stream".to_string(),
    }
  }

  /// The opener the reader thread runs. A JS stream's chunks cross on a
  /// bounded channel: the pump (`pump_stream`) runs on the JS thread, the
  /// reader thread reads the channel as a byte stream.
  fn into_opener(self, ctx: &Ctx<'js>, user_agent: String, limits: Option<Limits>) -> Opener {
    match self {
      MediaSource::Spec(source) => Box::new(move || source.open(&user_agent, limits)),
      MediaSource::File(open) => Box::new(move || {
        let reader = open().map_err(io::Error::other)?;
        forge::source::from_seekable(reader)
      }),
      MediaSource::Stream(stream) => {
        let bytes = pump_stream(ctx, stream);
        Box::new(move || forge::source::from_stream(bytes))
      }
    }
  }
}

/// Drive a JS byte stream chunk by chunk into a channel, and hand the
/// channel's end out as a `ByteStream`. The pump is a task on the JS thread
/// that waits for room in the channel (`STREAM_SOURCE_CHUNKS`), so the JS
/// stream is pulled only as far as the reader consumes; a reader that is
/// gone (the player closed) ends the pump, which cancels the JS stream.
/// A throw or a rejection in the JS stream ends the byte stream with an
/// error, which the reader reports as `network`.
fn pump_stream<'js>(ctx: &Ctx<'js>, stream: Object<'js>) -> ByteStream {
  let (tx, bytes) = forge::stream::channel(STREAM_SOURCE_CHUNKS);
  let task_ctx = ctx.clone();
  ctx.spawn(async move {
    let ctx = task_ctx;
    let sender = tx.clone();
    let driven = drive_async_iterable(&ctx, stream, async move |chunk: Vec<u8>| sender.send(chunk).await).await;
    if let Err(e) = driven {
      tx.fail(e).await;
    }
  });
  bytes
}

// A string goes through the source rule (a bad scheme is a programming
// error and throws); an object is a file() or a ReadableStream of bytes
// (anything async-iterable that is not a file()).
fn read_source<'js>(ctx: &Ctx<'js>, source: Value<'js>) -> rquickjs::Result<MediaSource<'js>> {
  if let Some(spec) = source.as_string() {
    let spec = spec.to_string()?;
    return Source::parse(&spec)
      .map(MediaSource::Spec)
      .map_err(|e| Exception::throw_type(ctx, &format!("openVideo: {e}")));
  }
  if let Some(obj) = source.as_object() {
    if obj.get::<_, Option<String>>("path")?.is_none() && is_async_iterable(&source)? {
      return Ok(MediaSource::Stream(obj.clone()));
    }
    return SeekableSource::opener(obj).map(MediaSource::File).map_err(|e| {
      Exception::throw_type(
        ctx,
        &format!("openVideo: source must be a path, an http(s) URL, a file() or a ReadableStream ({e})"),
      )
    });
  }
  Err(Exception::throw_type(ctx, "openVideo: source must be a path, an http(s) URL, a file() or a ReadableStream"))
}

/// The `{ latency? }` option: seconds behind the live edge to play at,
/// which makes the open a live one (see forge's `reader::Live`).
fn read_latency(ctx: &Ctx<'_>, options: &OptArg<Object<'_>>) -> rquickjs::Result<Option<Live>> {
  let Some(opts) = options.0.as_ref() else { return Ok(None) };
  match opts.get::<_, Option<f64>>("latency")? {
    None => Ok(None),
    Some(v) if v.is_finite() && v >= 0.0 => Ok(Some(Live::with_latency((v * US_PER_S) as i64))),
    Some(v) => {
      Err(Exception::throw_type(ctx, &format!("openVideo: latency must be a non-negative number of seconds, got {v}")))
    }
  }
}

/// The `{ audioDelay? }` option: seconds the output path delays the sound
/// (an HDMI or Bluetooth speaker's), `AUDIO_OUTPUT_LATENCY_US` when absent.
fn read_audio_delay(ctx: &Ctx<'_>, options: &OptArg<Object<'_>>) -> rquickjs::Result<i64> {
  let Some(opts) = options.0.as_ref() else { return Ok(AUDIO_OUTPUT_LATENCY_US) };
  match opts.get::<_, Option<f64>>("audioDelay")? {
    None => Ok(AUDIO_OUTPUT_LATENCY_US),
    Some(v) if v.is_finite() && v >= 0.0 => Ok((v * US_PER_S) as i64),
    Some(v) => Err(Exception::throw_type(
      ctx,
      &format!("openVideo: audioDelay must be a non-negative number of seconds, got {v}"),
    )),
  }
}

/// The `{ slot? }` option: the per-host limits a URL source takes its slot
/// from. The app's (`FetchLimits`) by default, `None` for `slot: false`;
/// without `http` there is no URL source and no limits.
fn read_limits<'js>(ctx: &Ctx<'js>, options: &OptArg<Object<'js>>) -> rquickjs::Result<Option<Limits>> {
  let slot = match options.0.as_ref() {
    Some(opts) => bool_opt(ctx, opts, "slot", "openVideo")?.unwrap_or(true),
    None => true,
  };
  #[cfg(feature = "http")]
  let limits =
    slot.then(|| ctx.userdata::<crate::standards_plugins::http::FetchLimits>().expect("fetch limits").0.clone());
  #[cfg(not(feature = "http"))]
  let limits = {
    let _ = slot;
    None
  };
  Ok(limits)
}

fn read_signal<'js>(options: &OptArg<Object<'js>>) -> rquickjs::Result<Option<Class<'js, AbortSignal<'js>>>> {
  match options.0.as_ref() {
    Some(opts) => opts.get::<_, Option<Class<AbortSignal>>>("signal"),
    None => Ok(None),
  }
}

/// A `VideoError`: an Error whose `kind` names what went wrong, for the app
/// to key on (a plane-to-texture fallback on "no-plane" only).
pub(super) fn video_error<'js>(ctx: &Ctx<'js>, error: &StreamError, prefix: &str) -> rquickjs::Result<Value<'js>> {
  let err = Exception::from_message(ctx.clone(), &format!("{prefix}{}", error.message))?;
  define_field(&err, "kind", error.kind.name())?;
  Ok(err.into_value())
}

/// The open: the reader thread reads the header, and the promise settles
/// from a task racing that answer against the abort signal and the
/// timeout. The player is built on this thread once the header is in. A
/// plane open takes the platform's one plane slot at the call.
fn open_impl<'js>(ctx: Ctx<'js>, source: Value<'js>, options: OptArg<Object<'js>>) -> rquickjs::Result<Promise<'js>> {
  // A malformed option or source is a programming error and throws; an
  // unreadable or unsupported stream, or a platform without a plane, is
  // environmental: reject, never throw (the async-binding contract).
  let present = read_present(&ctx, &options)?;
  let bus = read_bus(&ctx, &options)?;
  let source = read_source(&ctx, source)?;
  let live = read_latency(&ctx, &options)?;
  let audio_delay_us = read_audio_delay(&ctx, &options)?;
  let signal = read_signal(&options)?;
  let limits = read_limits(&ctx, &options)?;
  let (promise, resolve, reject) = Promise::new(&ctx)?;
  let state = state(&ctx);
  let plane = matches!(present, Present::Plane { .. });
  if plane {
    if let Some(error) = plane_unavailable(&state) {
      reject.call::<_, ()>((video_error(&ctx, &error, "openVideo: ")?,))?;
      return Ok(promise);
    }
  }
  if let Some(sig) = &signal {
    if sig.borrow().aborted() {
      let reason = sig.borrow().reason(ctx.clone());
      reject.call::<_, ()>((reason,))?;
      return Ok(promise);
    }
  }
  #[cfg(target_os = "android")]
  if plane {
    state.0.plane_pending.set(true);
  }
  let label = source.label();
  let user_agent = crate::standards_plugins::http::user_agent(&ctx);
  let (reader, opened) = Reader::open_with(source.into_opener(&ctx, user_agent, limits), live);
  let aborted = signal.as_ref().map(crate::standards_plugins::abort::subscribe);
  let hold = crate::pending::PendingOps::of(&ctx).in_flight("video open");
  let task_ctx = ctx.clone();
  ctx.spawn(async move {
    enum Outcome {
      Opened(Result<MediaInfo, StreamError>),
      Aborted,
      TimedOut,
    }
    let timeout = tokio::time::sleep(Duration::from_millis(OPEN_TIMEOUT_MS));
    tokio::pin!(timeout);
    let outcome = tokio::select! {
      answer = opened => Outcome::Opened(answer.unwrap_or_else(|_| Err(StreamError::network("the reader stopped before answering")))),
      _ = async { match aborted { Some(subscription) => { let _ = subscription.rx.await; } None => std::future::pending::<()>().await } } => Outcome::Aborted,
      _ = &mut timeout => Outcome::TimedOut,
    };
    // A predecessor still closing holds the platform's one plane until its
    // worker has dropped the view; its removal must be posted before this
    // open's creation is. The list is read, not taken: the entries stay
    // the teardown's to hand over should the engine end mid-wait.
    #[cfg(target_os = "android")]
    if plane {
      let closing: Vec<Arc<Shared>> = state.0.closing.borrow().clone();
      for shared in closing {
        shared.exited().await;
      }
      state.0.plane_pending.set(false);
    }
    #[cfg(not(target_os = "android"))]
    let _ = plane;
    drop(hold);
    let ctx = task_ctx;
    let settled = match outcome {
      Outcome::Opened(Ok(info)) => match build_player(ctx.clone(), &state, reader, info, present, bus, audio_delay_us, label) {
        Ok(obj) => resolve.call::<_, ()>((obj,)),
        Err(e) => video_error(&ctx, &e, "openVideo: ").and_then(|err| reject.call::<_, ()>((err,))),
      },
      Outcome::Opened(Err(e)) => {
        drop(reader);
        video_error(&ctx, &e, "openVideo: ").and_then(|err| reject.call::<_, ()>((err,)))
      }
      Outcome::Aborted => {
        // Dropping the reader interrupts its read and cancels the source.
        drop(reader);
        let reason = signal.as_ref().map(|sig| sig.borrow().reason(ctx.clone()));
        reject.call::<_, ()>((reason,))
      }
      Outcome::TimedOut => {
        drop(reader);
        let error = StreamError::network(format!("no answer from the source within {OPEN_TIMEOUT_MS} ms"));
        video_error(&ctx, &error, "openVideo: ").and_then(|err| reject.call::<_, ()>((err,)))
      }
    };
    if let Err(e) = settled {
      log::warn!("[video] settle open: {e}");
    }
  });
  Ok(promise)
}

// Why a plane cannot be opened now, if it cannot: no plane on this
// platform, or one is open or opening (one at a time; the platform side
// refuses a second as well).
#[cfg(target_os = "android")]
fn plane_unavailable(state: &VideoPluginState) -> Option<StreamError> {
  let open = state.0.players.borrow().values().any(|e| matches!(e.kind, Kind::Plane));
  (open || state.0.plane_pending.get())
    .then(|| StreamError::new(ErrorKind::NoPlane, "a video plane is already open (one at a time; close it first)"))
}

#[cfg(not(target_os = "android"))]
fn plane_unavailable(_state: &VideoPluginState) -> Option<StreamError> {
  Some(StreamError::new(ErrorKind::NoPlane, "no video plane on this platform (present: \"plane\" is Android only)"))
}

/// The player over the opened stream: its audio sink, its presenter
/// (the texture and a sink on its latch, or the plane) and the worker, then
/// the bound object.
#[allow(clippy::too_many_arguments)]
fn build_player<'js>(
  ctx: Ctx<'js>,
  state: &VideoPluginState,
  reader: Reader,
  info: MediaInfo,
  present: Present,
  bus: Option<String>,
  audio_delay_us: i64,
  label: String,
) -> Result<Object<'js>, StreamError> {
  let gui = &state.0.gui;
  let silenced = alloy::clock::stepped();
  let (sink, audio) = open_sink(&info, bus.as_deref(), audio_delay_us, silenced);
  let has_audio = sink.is_some();
  let opened = match present {
    Present::Texture => open_texture_player(gui, reader, &info, audio, &label),
    Present::Plane { fit } => open_plane_player(gui, reader, &info, audio, fit),
  };
  let (player, kind) = match opened {
    Ok(opened) => opened,
    Err(e) => {
      if let Some(sink) = sink {
        mixer().destroy_pcm_sink(sink);
      }
      return Err(e);
    }
  };
  let texture = match &kind {
    Kind::Texture { texture, .. } => Some(*texture),
    #[cfg(target_os = "android")]
    Kind::Plane => None,
  };
  let shared = player.shared();
  let id = state.0.next_id.get() + 1;
  state.0.next_id.set(id);
  state.0.players.borrow_mut().insert(id, Entry { player, sink, silenced, kind });
  build_object(ctx, id, &info, has_audio, texture, shared)
}

// The texture player: a YUV texture for the decoder's layout and the
// stream's color facts, borrowed by the player, and the worker over a sink
// on its latch, scheduling on alloy's clock (the raster thread's deadlines
// are on the same one).
fn open_texture_player(
  gui: &super::Gui,
  reader: Reader,
  info: &MediaInfo,
  audio: Option<AudioOutput>,
  label: &str,
) -> Result<(Player, Kind), StreamError> {
  let layout = match forge::video::decoded_layout() {
    PixelLayout::Nv12 => alloy::YuvLayout::Nv12,
    PixelLayout::I420 => alloy::YuvLayout::I420,
  };
  let matrix = if info.bt709 { alloy::YuvMatrix::Bt709 } else { alloy::YuvMatrix::Bt601 };
  let range = if info.full_range { alloy::YuvRange::Full } else { alloy::YuvRange::Limited };
  let texture = gui
    .alloy
    .create_yuv_texture(
      info.width,
      info.height,
      layout,
      matrix,
      range,
      alloy::SamplerState::default(),
      Some(format!("video:{label}")),
    )
    .map_err(StreamError::decode)?;
  // The player owns its texture: freed by close(), never by the app.
  gui.alloy.borrow_texture(texture);
  let opened = (|| {
    let request = gui.platform.frame_request_handle();
    let frames = gui.alloy.yuv_frame_sink(texture, request.clone()).map_err(StreamError::decode)?;
    let worker_sink = gui.alloy.yuv_frame_sink(texture, request).map_err(StreamError::decode)?;
    let clock = forge::video::Clock { now_ns: Box::new(alloy::clock::now_ns), stepped: alloy::clock::stepped() };
    let player = forge::video::open_texture(reader, Box::new(FrameSinkAdapter(worker_sink)), clock, audio)
      .map_err(StreamError::decode)?;
    Ok((player, Kind::Texture { texture, frames }))
  })();
  if opened.is_err() {
    gui.alloy.release_borrowed(texture);
  }
  opened
}

// The plane player: the platform's plane for the picture's size, its vsync
// grid for the release snap, and the worker over the codec on its surface,
// which owns the plane from here.
#[cfg(target_os = "android")]
fn open_plane_player(
  _gui: &super::Gui,
  reader: Reader,
  info: &MediaInfo,
  audio: Option<AudioOutput>,
  fit: PlaneFit,
) -> Result<(Player, Kind), StreamError> {
  use forge::video::transport::VsyncGrid;
  use ore::video_plane::{PlaneFit as OreFit, VideoPlane};

  let fit = match fit {
    PlaneFit::Contain => OreFit::Contain,
    PlaneFit::Cover => OreFit::Cover,
  };
  let plane = VideoPlane::create(info.width, info.height, fit).map_err(|e| StreamError::new(ErrorKind::NoPlane, e))?;
  // The display's vsync grid: the period the plane read from the display,
  // the phase from the samples its view keeps reporting.
  let vsync =
    plane.refresh_period_ns().map(|period_ns| VsyncGrid { period_ns, sample_ns: Box::new(ore::video_plane::vsync_ns) });
  let lost = Box::new(ore::video_plane::lost);
  let window = plane.native_window().clone();
  let player =
    forge::video::open_plane(reader, window, Box::new(plane), vsync, audio, lost).map_err(StreamError::decode)?;
  Ok((player, Kind::Plane))
}

#[cfg(not(target_os = "android"))]
fn open_plane_player(
  _gui: &super::Gui,
  _reader: Reader,
  _info: &MediaInfo,
  _audio: Option<AudioOutput>,
  _fit: PlaneFit,
) -> Result<(Player, Kind), StreamError> {
  // Refused at the call (see `plane_unavailable`); never reached.
  Err(StreamError::new(ErrorKind::NoPlane, "no video plane on this platform"))
}

// The bound object both players share; `texture` is the texture player's
// output id.
fn build_object<'js>(
  ctx: Ctx<'js>,
  id: u64,
  info: &MediaInfo,
  has_audio: bool,
  texture: Option<u64>,
  shared: Arc<Shared>,
) -> Result<Object<'js>, StreamError> {
  let build = || -> rquickjs::Result<Object<'js>> {
    let obj = Object::new(ctx.clone())?;
    if let Some(texture) = texture {
      define_field(&obj, "texture", texture)?;
    }
    define_field(&obj, "width", info.width)?;
    define_field(&obj, "height", info.height)?;
    // None (undefined in JS) when the source has no duration: a live stream.
    define_field(&obj, "duration", info.duration_us.map(|d| d as f64 / 1_000_000.0))?;
    define_field(&obj, "hasAudio", has_audio)?;
    define_field(&obj, "seekable", info.seekable)?;
    define_field(&obj, "play", Function::new(ctx.clone(), move |ctx: Ctx<'_>| play_impl(ctx, id))?)?;
    define_field(&obj, "pause", Function::new(ctx.clone(), move |ctx: Ctx<'_>| pause_impl(ctx, id))?)?;
    define_field(
      &obj,
      "seek",
      Function::new(ctx.clone(), move |ctx: Ctx<'_>, seconds: f64| seek_impl(ctx, id, seconds))?,
    )?;
    define_field(&obj, "playing", Function::new(ctx.clone(), move |ctx: Ctx<'_>| playing_impl(ctx, id))?)?;
    define_field(&obj, "currentTime", Function::new(ctx.clone(), move |ctx: Ctx<'_>| current_time_impl(ctx, id))?)?;
    define_field(&obj, "finished", Function::new(ctx.clone(), move |ctx: Ctx<'_>| finished_impl(ctx, id))?)?;
    define_field(&obj, "buffering", Function::new(ctx.clone(), move |ctx: Ctx<'_>| buffering_impl(ctx, id))?)?;
    define_field(
      &obj,
      "setGain",
      Function::new(ctx.clone(), gain_builder(move |ctx, gain, options| set_gain_impl(ctx, id, gain, options)))?,
    )?;
    define_field(&obj, "error", Function::new(ctx.clone(), value_builder(move |ctx| error_impl(ctx, id)))?)?;
    // The one-shot: resolves with the failure that stops playback, with
    // undefined when the player closes without one.
    let (failed, resolve_failed, _reject) = Promise::new(&ctx)?;
    let failed_ctx = ctx.clone();
    ctx.spawn(async move {
      let outcome = shared.failed().await;
      let value = match outcome.as_ref() {
        Some(error) => video_error(&failed_ctx, error, ""),
        None => Ok(Value::new_undefined(failed_ctx.clone())),
      };
      if let Err(e) = value.and_then(|v| resolve_failed.call::<_, ()>((v,))) {
        log::warn!("[video] settle failed: {e}");
      }
    });
    define_field(&obj, "failed", failed)?;
    define_field(&obj, "close", Function::new(ctx.clone(), move |ctx: Ctx<'_>| close_impl(ctx, id))?)?;
    Ok(obj)
  };
  build().map_err(|e| StreamError::decode(format!("build player object: {e}")))
}

/// Force the `for<'js>` HRTB on a capturing closure that returns a `'js`-bound
/// `Value` (see flux/CLAUDE.md "Ctx and the 'js lifetime").
fn value_builder<F>(f: F) -> F
where
  F: for<'js> Fn(Ctx<'js>) -> rquickjs::Result<Value<'js>>,
{
  f
}

/// The same coercion for the gain setter, whose `Ctx` and options bag must
/// share one `'js`.
fn gain_builder<F>(f: F) -> F
where
  F: for<'js> Fn(Ctx<'js>, f32, OptArg<Object<'js>>) -> rquickjs::Result<()>,
{
  f
}

/// setGain(gain, { rampMs? }): the audio track's volume, on its sink. A
/// no-op for a player without one, or with a silenced one.
fn set_gain_impl<'js>(ctx: Ctx<'js>, id: u64, gain: f32, options: OptArg<Object<'js>>) -> rquickjs::Result<()> {
  if !gain.is_finite() || gain < 0.0 {
    return Err(Exception::throw_type(&ctx, "setGain: gain must be a finite number >= 0"));
  }
  let ramp_ms = match options.0.as_ref() {
    Some(opts) => opts.get::<_, Option<f64>>("rampMs")?.unwrap_or(0.0),
    None => 0.0,
  };
  if !ramp_ms.is_finite() || ramp_ms < 0.0 {
    return Err(Exception::throw_type(&ctx, "setGain: rampMs must be a finite number >= 0"));
  }
  let Some(Some(sink)) = with_entry(&ctx, id, |e| e.sink.filter(|_| !e.silenced)) else { return Ok(()) };
  mixer().set_pcm_sink_gain(sink, gain, ramp_ms).map_err(|e| Exception::throw_message(&ctx, &format!("setGain: {e}")))
}

// Run `f` on the entry `id`, None once closed (a late call on a closed
// player is a no-op, not an error).
fn with_entry<T>(ctx: &Ctx<'_>, id: u64, f: impl FnOnce(&Entry) -> T) -> Option<T> {
  let state = state(ctx);
  let players = state.0.players.borrow();
  players.get(&id).map(f)
}

fn play_impl(ctx: Ctx<'_>, id: u64) {
  with_entry(&ctx, id, |e| {
    e.player.play();
    // The texture's standing demand starts with the call, not with the
    // worker's first pass: the frame after play is built at once, and a
    // stepped consumer waits for the first frame instead of capturing
    // without it.
    #[allow(irrefutable_let_patterns)]
    if let Kind::Texture { frames, .. } = &e.kind {
      frames.set_playing(true);
    }
  });
}

fn pause_impl(ctx: Ctx<'_>, id: u64) {
  with_entry(&ctx, id, |e| e.player.pause());
}

fn seek_impl(ctx: Ctx<'_>, id: u64, seconds: f64) {
  with_entry(&ctx, id, |e| e.player.seek((seconds.max(0.0) * 1_000_000.0) as i64));
}

fn playing_impl(ctx: Ctx<'_>, id: u64) -> bool {
  with_entry(&ctx, id, |e| e.player.playing()).unwrap_or(false)
}

// The frame on screen for a texture player (the latch's last take), the
// frame last released for a plane.
fn current_time_impl(ctx: Ctx<'_>, id: u64) -> f64 {
  let position_us = with_entry(&ctx, id, |e| match &e.kind {
    Kind::Texture { frames, .. } => frames.shown_pts_us().unwrap_or(0),
    #[cfg(target_os = "android")]
    Kind::Plane => e.player.position_us(),
  });
  position_us.unwrap_or(0) as f64 / 1_000_000.0
}

// A plane whose surface the platform took (backgrounded) is finished too:
// the codec has nothing to render into.
fn finished_impl(ctx: Ctx<'_>, id: u64) -> bool {
  with_entry(&ctx, id, |e| e.player.finished() || plane_lost(&e.kind)).unwrap_or(true)
}

#[cfg(target_os = "android")]
fn plane_lost(kind: &Kind) -> bool {
  matches!(kind, Kind::Plane) && ore::video_plane::lost()
}

#[cfg(not(target_os = "android"))]
fn plane_lost(_kind: &Kind) -> bool {
  false
}

fn buffering_impl(ctx: Ctx<'_>, id: u64) -> bool {
  with_entry(&ctx, id, |e| e.player.buffering()).unwrap_or(false)
}

fn error_impl<'js>(ctx: Ctx<'js>, id: u64) -> rquickjs::Result<Value<'js>> {
  match with_entry(&ctx, id, |e| e.player.error()).flatten() {
    Some(error) => video_error(&ctx, &error, ""),
    None => Ok(Value::new_undefined(ctx)),
  }
}

fn close_impl(ctx: Ctx<'_>, id: u64) {
  let state = state(&ctx);
  // Take it out first, then tear down outside the borrow.
  let entry = state.0.players.borrow_mut().remove(&id);
  if let Some(entry) = entry {
    let shared = close_entry(&state.0.gui, entry);
    let mut closing = state.0.closing.borrow_mut();
    closing.retain(|worker| !worker.has_exited());
    closing.push(shared);
  }
}
