// The alloy-backed GUI marshalling layer: rquickjs bindings for the render tree
// and capture devices, kept here (behind the `gui` feature) rather than in
// lattice so any flux + alloy app can use them and a second engine re-binds
// them symmetrically. Generic GUI capabilities only; app-specific features
// (e.g. the app surface, dev tooling) keep their core + binding in lattice.

pub mod audio;
pub mod camera;
pub mod events;
pub mod font;
pub mod frame;
pub mod gpu;
pub mod input;
pub mod inspect;
pub mod microphone;
pub(crate) mod properties;
pub mod raf;
#[cfg(feature = "video-encode")]
pub mod record;
pub mod spatial;
pub mod tree;
pub mod value;
#[cfg(feature = "video")]
pub mod video;

// The read half of the property adapter, for inspection surfaces (the dev
// connection's tree query); the write half stays crate-internal behind
// setProperty.
pub use properties::transition::anim_prop_name;
pub use properties::{read_jsx, ReadValue};

use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use rquickjs::{Ctx, JsLifetime};

use alloy::rendertree::{PlatformContext, RenderTree};
use alloy::AlloyCommand;

use crate::engine::FluxEngineBuilder;

/// The host instances every gui plugin shares, stored once by `install`
/// before any plugin runs: the alloy context (rendering, textures, capture,
/// spatial, media), the platform handle (frame requests, window facts) and
/// the engine's teardown handle. A plugin with data of its own holds this
/// by pointer in its state (`gui`); one without reads it through `gui(&ctx)`.
///
/// Every plugin owns what it opens: its state holds the sessions, tracks,
/// players and ids it handed the app and releases them in `Drop`, so an
/// engine's end releases everything its app held and the host maintains no
/// list of what to clean up after one. A release that outlives the drop (a
/// worker still stopping its codec) is handed to the host through
/// `teardown`, which awaits it before the next engine exists.
pub(crate) struct Gui {
  pub(crate) alloy: Arc<alloy::Context>,
  pub(crate) platform: Arc<PlatformContext>,
  // Read by the plugins whose release outlives their drop (video so far).
  #[cfg_attr(not(feature = "video"), allow(dead_code))]
  pub(crate) teardown: Teardown,
  /// The per-frame hooks modules registered (`frame::on_advance`).
  pub(crate) ticks: RefCell<Vec<Tick>>,
  /// The reasons of the ticks that asked for the next frame this frame:
  /// standing demand `frame::draw` re-requests past its gate.
  pub(crate) ticking: RefCell<Vec<&'static str>>,
  /// The native motion still running as of this frame's `frame::advance`:
  /// standing demand `frame::draw` re-requests past its gate, the way
  /// `ticking` is, and the reasons it already reported.
  pub(crate) motion: Cell<NativeMotion>,
  /// The number of the latest frame `frame::deliver` handed to JS (see
  /// `frame::current_frame`).
  pub(crate) frame: Cell<u64>,
}

/// What `frame::advance` found still running, per mover.
#[derive(Clone, Copy, Default)]
pub(crate) struct NativeMotion {
  pub(crate) players: bool,
  pub(crate) transitions: bool,
}

impl NativeMotion {
  pub(crate) fn any(self) -> bool {
    self.players || self.transitions
  }
}

/// A per-frame hook a module registered (see `frame::on_advance`): run in
/// `advance` with the frame's app time; true asks for the next frame under
/// `reason`.
pub(crate) struct Tick {
  pub(crate) reason: &'static str,
  pub(crate) run: Box<dyn for<'js> FnMut(&Ctx<'js>, f64) -> bool>,
}

/// What an engine's teardown leaves in flight: the exits the gui plugins'
/// drops hand over (a video worker still releasing its codec and the
/// plane's surface) for the host to await, bounded, before it builds the
/// next engine. The host creates one per engine and lends it through
/// `GuiHost`; the swap is sequential, so a resource the old engine held is
/// free by the time the new one asks for it.
#[derive(Clone, Default)]
pub struct Teardown(Arc<Mutex<Vec<Exit>>>);

type Exit = Pin<Box<dyn Future<Output = ()> + Send>>;

impl Teardown {
  /// Hand the host one more exit to await.
  pub fn defer(&self, exit: impl Future<Output = ()> + Send + 'static) {
    self.0.lock().unwrap_or_else(PoisonError::into_inner).push(Box::pin(exit));
  }

  /// Await every exit handed over, within `deadline` in all. Returns how
  /// many had not exited when the deadline hit (0: a clean teardown).
  pub async fn wait(&self, deadline: Duration) -> usize {
    let exits = std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner));
    let started = Instant::now();
    let mut left = exits.len();
    for exit in exits {
      let remaining = deadline.saturating_sub(started.elapsed());
      if tokio::time::timeout(remaining, exit).await.is_err() {
        break;
      }
      left -= 1;
    }
    left
  }
}

/// How often a waiter on a device open (a camera, a microphone) polls its
/// session between frames, ms: a frame period, so the answer lands about
/// when a client's own tick would have found it, while the poll stays
/// cheap (a non-blocking SDL read or two).
pub(crate) const OPEN_POLL_MS: u64 = 16;

#[derive(Clone, JsLifetime)]
struct GuiState(#[qjs(skip_trace)] Rc<Gui>);

/// A `timeScale` argument as the element tree's prop and the spatial
/// arena's `setTimeScale` both take it: null or undefined declares nothing,
/// a number passes alloy's one range check (`check_time_scale`). Anything
/// else, and a number out of range, throws a TypeError prefixed with the
/// `site`, so every package refuses with the same words.
pub(crate) fn time_scale_arg(ctx: &Ctx<'_>, value: &rquickjs::Value<'_>, site: &str) -> rquickjs::Result<Option<f64>> {
  if value.is_null() || value.is_undefined() {
    return Ok(None);
  }
  let checked = match value.as_number() {
    Some(scale) => alloy::motion::check_time_scale(scale),
    None => {
      // Named the way a script names it (`typeof`, a string quoted, a
      // boolean as its value), so the 2d and 3d checks in JS read the same.
      use rquickjs::Type;
      let shown = match value.type_of() {
        Type::String => format!("\"{}\"", value.as_string().and_then(|s| s.to_string().ok()).unwrap_or_default()),
        Type::Bool => value.as_bool().unwrap_or_default().to_string(),
        Type::Symbol => "symbol".to_string(),
        Type::BigInt => "bigint".to_string(),
        Type::Function | Type::Constructor => "function".to_string(),
        Type::Array => "array".to_string(),
        _ => "object".to_string(),
      };
      Err(format!("{}; got {shown}", alloy::motion::TIME_SCALE_RULE))
    }
  };
  checked.map(Some).map_err(|msg| rquickjs::Exception::throw_type(ctx, &format!("{site}: {msg}")))
}

pub(crate) fn gui(ctx: &Ctx<'_>) -> Rc<Gui> {
  ctx.userdata::<GuiState>().expect("gui state userdata").0.clone()
}

/// None before the GUI is installed (the per-frame hooks are no-ops then).
pub(crate) fn try_gui(ctx: &Ctx<'_>) -> Option<Rc<Gui>> {
  ctx.userdata::<GuiState>().map(|g| g.0.clone())
}

/// The alloy context for the runner's out-of-frame queries (a dev-server
/// snapshot, the GPU inventory, a texture or buffer read), which run on the
/// JS thread with a `Ctx` in hand. None before the GUI is installed.
/// Ask for a frame on behalf of the embedder (the request latch, as a tree
/// write sets it). No-op before the GUI is installed.
pub fn request_frame(ctx: &Ctx<'_>) {
  if let Some(gui) = try_gui(ctx) {
    gui.platform.request_frame();
  }
}

pub fn alloy_context(ctx: &Ctx<'_>) -> Option<Arc<alloy::Context>> {
  try_gui(ctx).map(|g| g.alloy.clone())
}

/// The counters of the calling thread's mixer (`flux:audio`'s), for the
/// runner's stats queries, which run on the JS thread. None while the
/// mixer has not opened its device.
pub fn audio_stats() -> Option<forge::audio::mixer::AudioStats> {
  audio::mixer().audio_stats()
}

/// Close the calling thread's mixer device and free its voices: the host
/// calls it on the JS thread once its engines are gone, before SDL shuts
/// down (`forge::audio::mixer::Mixer::close`).
pub fn close_audio() {
  audio::mixer().close();
}

/// The UI side of a GL context recovery (okf/done/gpu-context-loss.md),
/// from alloy's `ContextRestored` event: the render tree's paint caches and
/// text layers go (textures of the dead context), the platform's text
/// state forgets its GPU side, the texture and paint shader registries take
/// the new handles and the raster thread is resynced, and a frame is
/// requested to rebuild everything. `lost` is trimmed of what the engine refills itself (the
/// text atlas) before the app hears it. No-op before the GUI is installed.
pub(crate) fn restore_context(
  ctx: &Ctx<'_>,
  handles: Vec<(u64, alloy::renderer::Texture)>,
  paint_shaders: Vec<(u64, alloy::renderer::PaintShader)>,
  lost: &mut alloy::LostContent,
) {
  let Some(gui) = try_gui(ctx) else { return };
  if let Some(tree) = ctx.userdata::<tree::SharedRenderTree>() {
    tree.0.borrow_mut().drop_paint_caches();
  }
  gui.platform.gpu_reset();
  gui.alloy.restore_handles(handles, paint_shaders);
  if let Some(atlas) = gui.platform.text_atlas_texture_id() {
    lost.textures.retain(|id| *id != atlas);
  }
  gui.platform.request_frame();
}

/// The host instances the GUI bindings need, owned by the runner (lattice) and
/// lent to flux at engine-build time. flux owns which plugins exist and the
/// order they register in; the runner only supplies the instances. Grows a
/// field per plugin cluster as they move in - but only for clusters that need
/// host instances (pointer input, for example, is self-contained and has none).
pub struct GuiHost {
  pub platform: Arc<PlatformContext>,
  pub alloy: Arc<alloy::Context>,
  /// The (freshly created) render tree this engine drives. Moved into the tree
  /// plugin; recreated by the runner on every reload.
  pub render_tree: RenderTree,
  /// Channel to the render thread for tree-driven alloy commands (text input).
  pub alloy_cmd_tx: Sender<AlloyCommand>,
  /// The handle the host awaits after this engine is dropped (see
  /// `Teardown`); one per engine.
  pub teardown: Teardown,
}

/// Register the GUI plugin set onto the engine builder. The single seam the
/// runner calls: it must not need to know individual plugin init functions or
/// their registration order, and per frame it drives them through `frame`
/// (`advance`, `deliver`, `draw`) rather than the plugins' own hooks or the
/// tree itself.
pub fn install(builder: FluxEngineBuilder, host: GuiHost) -> FluxEngineBuilder {
  let GuiHost { platform, alloy, render_tree, alloy_cmd_tx, teardown } = host;
  // A sort job finishing on the sort thread latches a frame request before
  // it wakes the loop, like a camera frame or a glyph cell.
  alloy.set_frame_request_latch(platform.frame_request_handle());
  // navigator.clipboard is a web-standard surface (standards_plugins) over
  // ore; it needs the windowing platform's video subsystem, so it installs
  // here at the gui seam and a headless flux has none. flux:dialog
  // (ore_plugins) needs the window too, and installs here for the same
  // reason.
  // The render tree and the capture/render devices are all `flux:*` modules
  // (registered below); only the web-standard rAF stays a global. The shared
  // host state goes in first; the plugins with data of their own store it
  // in userdata before any import, and the module surfaces read it in their
  // `evaluate`.
  let builder = builder
    .plugin(move |ctx| {
      ctx
        .store_userdata(GuiState(Rc::new(Gui {
          alloy,
          platform,
          teardown,
          ticks: RefCell::new(Vec::new()),
          ticking: RefCell::new(Vec::new()),
          motion: Cell::new(NativeMotion::default()),
          frame: Cell::new(0),
        })))
        .expect("store gui state");
    })
    .plugin(move |ctx| tree::store_state(&ctx, render_tree, alloy_cmd_tx))
    .plugin(|ctx| input::store_state(&ctx))
    .plugin(|ctx| raf::init(&ctx))
    // The frame protocol hands out the idle periods (`frame::idle`).
    .plugin(|ctx| crate::standards_plugins::time::install_idle_periods(&ctx))
    .plugin(|ctx| gpu::store_state(&ctx))
    .plugin(|ctx| camera::store_state(&ctx))
    .plugin(|ctx| microphone::store_state(&ctx))
    .plugin(|ctx| audio::store_state(&ctx))
    .plugin(|ctx| spatial::store_state(&ctx))
    .plugin(|ctx| font::store_state(&ctx))
    .plugin(|ctx| {
      crate::standards_plugins::clipboard::store_state(&ctx);
      crate::standards_plugins::clipboard::init_clipboard(&ctx);
    })
    .plugin(|ctx| crate::ore_plugins::dialog::store_state(&ctx))
    .plugin(register_capabilities)
    .module("flux:rendertree", tree::RenderTreeModule)
    .module("flux:camera", camera::CameraModule)
    .module("flux:microphone", microphone::MicrophoneModule)
    .module("flux:audio", audio::AudioModule)
    .module("flux:gpu", gpu::GpuModule)
    .module("flux:spatial", spatial::SpatialModule)
    .module("flux:font", font::FontModule)
    .module("flux:dialog", crate::ore_plugins::dialog::DialogModule);
  #[cfg(feature = "video")]
  let builder = builder.plugin(|ctx| video::store_state(&ctx)).module("flux:video", video::VideoModule);
  #[cfg(feature = "video-encode")]
  let builder = builder.plugin(|ctx| record::store_state(&ctx));
  builder
}

/// Capability names the gui feature adds on top of `BASE_CAPABILITIES`:
/// the build's facts, the one list behind both `register_capabilities` (an
/// engine's) and `flux::capabilities` (the build's, without a context).
/// Whether the platform can show a file dialog or carry an image on its
/// clipboard is no build fact and not listed here: `Flux.availability`
/// reports it ("dialog", "clipboard-image").
#[cfg(feature = "video")]
pub const GUI_CAPABILITIES: &[&str] = &[
  camera::CAPABILITY,
  microphone::CAPABILITY,
  "audio",
  "gpu",
  "spatial",
  "font",
  "video",
  #[cfg(feature = "video-encode")]
  "video-encode",
];
#[cfg(not(feature = "video"))]
pub const GUI_CAPABILITIES: &[&str] = &[camera::CAPABILITY, microphone::CAPABILITY, "audio", "gpu", "spatial", "font"];

/// List the gui capability names in `Flux.capabilities`; a plugin, since
/// `install` is the gui-feature seam.
fn register_capabilities(ctx: Ctx<'_>) {
  for name in GUI_CAPABILITIES {
    crate::add_capability(&ctx, name);
  }
}
