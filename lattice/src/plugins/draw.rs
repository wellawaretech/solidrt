use crate::frame_history::{FrameHistory, FrameRecord, Window};
use crate::overlay;
use crate::stats;
use alloy::rendertree::{self, PlatformContext};
use alloy::InputState;
use flux::{
  emit_event,
  gui::frame::Commit,
  rquickjs::{
    module::{Declarations, Exports, ModuleDef},
    Ctx as QuickJsContext, Function, JsLifetime,
  },
  CtxLogger,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

// Slow-frame warnings are throttled to one per this interval.
const SLOW_WARN_INTERVAL: Duration = Duration::from_secs(1);
// How often the post-layout handlers may run in one frame. They run again
// while their writes change the layout, or a size or an offset that a handler
// observes, so that a chain of measurements settles before the paint; this
// bounds a chain that never does, and its rest waits for the next frame. Four
// is what a virtualized list takes (mount the rows of the offset, measure
// them, correct the offset for what they turned out to be) and one more for a
// list inside a row. Browsers bound the same loop, of ResizeObserver, by
// depth.
const POST_LAYOUT_ROUNDS: u32 = 4;
// The frame-history window the HUD's GPU share is computed over, ms: the
// HUD refreshes once a second, so its figure covers the second just shown.
const HUD_GPU_WINDOW_MS: f64 = 1000.0;

// The host state the `sol:render` module binds, stashed in userdata by
// `store_state` before any import so the module's `evaluate` can build
// `renderFrame`. Also holds the draw loop's own frame-to-frame state (stats,
// overlay) so the body is callable both from the JS export and natively
// (see `render_now`). The tree it draws and the frame protocol over it are
// flux's (`frame::draw`).
#[derive(Clone, JsLifetime)]
struct RenderState(#[qjs(skip_trace)] Rc<RenderInner>);

struct RenderInner {
  platform: Arc<PlatformContext>,
  atx: Arc<alloy::Context>,
  input_state: Arc<InputState>,
  // Latest stats figures, published every frame for readers outside the draw
  // loop (the dev server's stats query answers from here).
  stats_snapshot: Arc<Mutex<stats::StatsSnapshot>>,
  stats: RefCell<stats::Stats>,
  // Raw per-rebuild records for the stats query's window summary (worst
  // frame, percentiles), the figures the smoothed Stats average away.
  history: Arc<Mutex<FrameHistory>>,
  // The dev-session facts the overlay's badge shows (see overlay::Badge):
  // written by the dev connection (go/connection.rs), which latches a frame
  // request on every edge so the change is drawn on an idle app.
  dev_installing: Arc<AtomicBool>,
  user_input_muted: Arc<AtomicBool>,
  // Whether the badge is drawn at all (the server's POST /stats?badge=).
  dev_badge: Arc<AtomicBool>,
  // Called once per engine, after its first rebuild: the tree exists and
  // the JS thread answers dev queries from here on (the go runtime reports
  // it to the dev server, which holds queries for it after a push).
  on_first_frame: Option<Box<dyn Fn() + Send + Sync>>,
  // Whether an overlay display list is currently installed on the raster
  // thread (see Context::set_overlay): drives the enable/disable edges
  // and the teardown clear in Drop.
  overlay_installed: Cell<bool>,
  // Last slow-frame warning: one line per second at most, so a sustained
  // storm reads as one warning per second in the logs, not one per frame.
  last_slow_warn: Cell<Option<Instant>>,
  // When the last "did not settle" warning went out (`lay_out`).
  last_unsettled_warn: Cell<Option<Instant>>,
  // Node count at the previous frame: the delta is what a slow-frame line
  // reports as nodesAdded, so a mount frame's honest build cost can be told
  // from steady-state jank.
  last_node_count: Cell<usize>,
  // Whether this engine has rebuilt a frame yet. Its first rebuild uploads
  // the textures, compiles what needs compiling and rasters everything once,
  // so a slow-frame line for it says so and a reader can dismiss it in one
  // glance instead of learning to skip every "Slow frame" after a reload.
  first_frame_done: Cell<bool>,
  // What the installed overlay was built against: window geometry (size,
  // display scale, safe area - the overlay is positioned in window space
  // raster-side) and what it shows (HUD on, badge). A change refreshes it
  // immediately rather than waiting out the once-per-second cadence.
  overlay_key: Cell<OverlayKey>,
  // The overlay's rasterized text, kept so the next refresh re-renders into
  // the same texture while its size holds, and the text it shows, so a due
  // refresh whose text is unchanged rasterizes nothing.
  overlay_image: RefCell<Option<alloy::rendertree::text::TextImage>>,
  overlay_text: RefCell<String>,
}

type OverlayKey = (f32, f32, f32, f32, f32, f32, f32, bool, Option<overlay::Badge>);

impl Drop for RenderInner {
  fn drop(&mut self) {
    // The overlay is this draw loop's state on the raster thread: clear it
    // with the engine, or an app switch leaves a stale HUD over the next
    // app's frames.
    if self.overlay_installed.get() {
      self.atx.set_overlay(None);
    }
  }
}

/// Stash the draw bridge's host state in userdata, before any import. The
/// `sol:render` surface is registered separately via `module`.
pub fn store_state(
  ctx: &QuickJsContext<'_>,
  platform: Arc<PlatformContext>,
  atx: Arc<alloy::Context>,
  input_state: Arc<InputState>,
  stats_snapshot: Arc<Mutex<stats::StatsSnapshot>>,
  history: Arc<Mutex<FrameHistory>>,
  dev_installing: Arc<AtomicBool>,
  dev_badge: Arc<AtomicBool>,
  user_input_muted: Arc<AtomicBool>,
  on_first_frame: Option<Box<dyn Fn() + Send + Sync>>,
) {
  ctx
    .store_userdata(RenderState(Rc::new(RenderInner {
      platform,
      atx,
      input_state,
      stats_snapshot,
      stats: RefCell::new(stats::Stats::new()),
      history,
      dev_installing,
      user_input_muted,
      dev_badge,
      on_first_frame,
      overlay_installed: Cell::new(false),
      last_slow_warn: Cell::new(None),
      last_unsettled_warn: Cell::new(None),
      last_node_count: Cell::new(0),
      first_frame_done: Cell::new(false),
      overlay_key: Cell::new((0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, false, None)),
      overlay_image: RefCell::new(None),
      overlay_text: RefCell::new(String::new()),
    })))
    .expect("store render state");
}

/// Run the per-frame draw directly - the same body the JS `renderFrame`
/// export wraps. The paused frame path (dev-tool clock control) calls this so
/// snapshot captures and damage-driven presents keep working while the render
/// event is gated; the demand gate inside makes an idle call free. No-op
/// before `store_state` ran.
/// The draw loop's stats latch and the frame history, for a reader on the
/// JS thread (an app test's `stats()`); None before the draw plugin's
/// state is stored.
#[cfg_attr(not(feature = "test"), allow(dead_code))]
pub(crate) fn stats_handles(
  ctx: &QuickJsContext<'_>,
) -> Option<(Arc<Mutex<stats::StatsSnapshot>>, Arc<Mutex<FrameHistory>>)> {
  ctx.userdata::<RenderState>().map(|s| (s.0.stats_snapshot.clone(), s.0.history.clone()))
}

pub fn render_now(ctx: &QuickJsContext<'_>) {
  if let Some(state) = ctx.userdata::<RenderState>() {
    state.0.render(ctx);
  }
}

/// The GL context was lost and recovered (okf/done/gpu-context-loss.md):
/// the overlay's rasterized text is a texture of the dead context, and the
/// raster thread starts over without an overlay, so forget both and the
/// next due refresh rasterizes and installs it afresh. Handing the dead
/// image in as `previous` fails the raster (an incomplete framebuffer) and
/// latches a GL error for the pass that follows.
pub fn gpu_reset(ctx: &QuickJsContext<'_>) {
  if let Some(state) = ctx.userdata::<RenderState>() {
    state.0.overlay_image.borrow_mut().take();
    state.0.overlay_installed.set(false);
  }
}

/// The `sol:render` module: `renderFrame()`, the runner's per-frame draw. Not
/// part of `flux:rendertree` because it bundles lattice-only policy (the
/// stats overlay and figures, the frame history, hover refresh, the
/// postLayout hook) around flux's frame protocol.
pub struct SolRenderModule;

impl ModuleDef for SolRenderModule {
  fn declare<'js>(decl: &Declarations<'js>) -> flux::rquickjs::Result<()> {
    decl.declare("renderFrame")?;
    Ok(())
  }

  fn evaluate<'js>(ctx: &QuickJsContext<'js>, exports: &Exports<'js>) -> flux::rquickjs::Result<()> {
    let state = ctx.userdata::<RenderState>().expect("render state userdata").clone();
    let render_frame_fn = Function::new(ctx.clone(), move |qtx: QuickJsContext<'_>| state.0.render(&qtx))?;

    exports.export("renderFrame", render_frame_fn)?;
    Ok(())
  }
}

// What the layout phase of a rebuild took (`RenderInner::lay_out`).
struct PostLayout {
  // How often the post-layout handlers ran.
  rounds: u32,
  // The bound ended it, with work left for the next frame.
  stopped: bool,
}

impl RenderInner {
  /// The layout phase of a rebuild: lay out, let the handlers see the result,
  /// and start over while they change it. A round reports what the observed
  /// nodes have to hear (onResize, onScroll) and then emits "postLayout"
  /// (onLayout, then the flush of everything the round wrote). The last
  /// layout is always one the handlers have seen or, past the bound, one the
  /// next frame shows them. No tree borrow is held while handlers run.
  fn lay_out(
    &self,
    qtx: &QuickJsContext<'_>,
    b: &mut flux::gui::frame::Build<'_>,
    phases: &mut stats::FramePhases,
  ) -> PostLayout {
    let lay_out = |b: &mut flux::gui::frame::Build<'_>, layout: &mut Duration| {
      let t = Instant::now();
      b.layout();
      *layout += t.elapsed();
    };
    lay_out(b, &mut phases.layout);
    let mut rounds = 0;
    let mut relaid = true;
    while relaid || b.has_observations() {
      if rounds == POST_LAYOUT_ROUNDS {
        b.carry_over("post-layout work past the round bound");
        self.warn_unsettled(qtx);
        return PostLayout { rounds, stopped: true };
      }
      let t = Instant::now();
      b.deliver_observations(qtx);
      rounds += 1;
      emit_event(qtx, "postLayout", rounds == POST_LAYOUT_ROUNDS);
      phases.post += t.elapsed();
      relaid = b.layout_dirty();
      if relaid {
        lay_out(b, &mut phases.layout);
      }
    }
    PostLayout { rounds, stopped: false }
  }

  // One line per interval, as for a slow frame: a loop that never settles
  // stops at the bound in every frame.
  fn warn_unsettled(&self, qtx: &QuickJsContext<'_>) {
    if self.last_unsettled_warn.get().is_some_and(|t| t.elapsed() < SLOW_WARN_INTERVAL) {
      return;
    }
    self.last_unsettled_warn.set(Some(Instant::now()));
    // What is known is that the last round still changed something: a chain
    // that ends right there reads the same as one that never ends.
    qtx.logger().warn(&format!(
      "Layout or a scroll offset still changed in the last of the {POST_LAYOUT_ROUNDS} post-layout rounds of a frame, so the onLayout, onResize and onScroll handlers go on in the next one. When this repeats, a handler writes another value each time it runs: write only what differs"
    ));
  }

  fn render(&self, qtx: &QuickJsContext<'_>) {
    let platform = &*self.platform;
    let atx = &*self.atx;
    let input_state = &*self.input_state;
    let stats_snapshot = &self.stats_snapshot;
    let stats = &self.stats;

    // The overlay (the dev-session badge, the stats HUD when toggled on) is
    // its own demand source: its per-second figures keep changing while the
    // app is idle, so a due refresh forces a frame so the line stays live,
    // and an edge (show/clear, badge change) forces one to draw it.
    // Refreshing costs no rebuild: the overlay is retained raster-side and
    // drawn over the finished frame (see Context::set_overlay). Latched
    // before record_js below: its refresh() resets the same once-per-second
    // timer, so a read after it would never see a due overlay.
    let stats_on = platform.stats_enabled();
    // The badge shows only MUTED or INSTALLING (a plain connection shows
    // nothing) and carries no figures, so a badge alone refreshes to the
    // same text and draws no frame. With no badge (none due, or switched
    // off) and the stats off there is no overlay at all, so nothing forces
    // the once-per-second refresh frame.
    let badge = if !self.dev_badge.load(Ordering::Relaxed) {
      None
    } else if self.dev_installing.load(Ordering::Relaxed) {
      Some(overlay::Badge::Installing)
    } else if self.user_input_muted.load(Ordering::Relaxed) {
      Some(overlay::Badge::Muted)
    } else {
      None
    };
    let overlay_on = stats_on || badge.is_some();
    let win = platform.window_size();
    let sa = platform.safe_area();
    let overlay_key: OverlayKey = (
      win.0,
      win.1,
      platform.display_scale(),
      sa.origin.x,
      sa.origin.y,
      sa.size.width,
      sa.size.height,
      stats_on,
      badge,
    );
    // A refresh may be due: the overlay is new, its placement changed, or
    // the figures' refresh interval passed. Whether it is due waits for the
    // figures below: a due refresh whose text is unchanged (a badge over an
    // idle app, the same FPS) is skipped, since the raster would be the same.
    let overlay_stale = overlay_on
      && (!self.overlay_installed.get() || self.overlay_key.get() != overlay_key || stats.borrow().overlay_due());
    let overlay_clear = !overlay_on && self.overlay_installed.get();
    // The frame the runtime stamped for us (see frame::RenderFrame). Its
    // start is consumed here, so a native call with no render event (the
    // paused path) reads a zero JS cost instead of the stale stamp of the
    // last delivered frame; frame index and period stay for the record.
    let render_frame = crate::frame::RENDER_FRAME.with(|c| {
      let rf = c.get();
      c.set(crate::frame::RenderFrame { start: None, ..rf });
      rf
    });
    // The frame's JS cost (timers, rAF, onFrame + flush), measured natively:
    // time since the instant stamped before the frame was delivered, now
    // that the render handler has reached draw(). Recorded for every frame
    // (gated ones too, since flush still ran), with the FFI prop writes that
    // flush produced.
    let js_ms = render_frame.start.map(|t| t.elapsed().as_secs_f32() * 1000.0).unwrap_or(0.0);
    let set_count = flux::gui::tree::SETPROP_COUNT.with(|c| c.replace(0));
    stats.borrow_mut().record_js(js_ms, set_count);
    // The figures as of this frame: published for out-of-loop readers on every
    // frame event, gated or not, so a query sees current numbers even while
    // the demand gate skips draws; and what the HUD below renders.
    let text_atlas = platform.text_atlas().size();
    let snap = stats.borrow().snapshot(
      render_frame.frame,
      platform.fps(),
      atx.textures.len(),
      text_atlas,
      flux::heap::stats(qtx),
    );
    *stats_snapshot.lock().expect("stats snapshot lock poisoned") = snap;
    let overlay_text = overlay_stale.then(|| {
      // The HUD's raster rates (its GPU share, the renderer's instances and
      // draw calls): the frame history's own figures over the last second,
      // read only when the HUD is drawn.
      let rates = stats_on
        .then(|| {
          let now_ms = crate::frame_history::now_ms();
          let history = self.history.lock().expect("frame history lock poisoned");
          history.summarize(Window::Ms(HUD_GPU_WINDOW_MS), now_ms).and_then(|w| w.raster_rates)
        })
        .flatten();
      overlay::text(&snap, rates.as_ref(), stats_on, badge)
    });
    let overlay_refresh = overlay_text.as_ref().is_some_and(|text| {
      !self.overlay_installed.get() || self.overlay_key.get() != overlay_key || *text != *self.overlay_text.borrow()
    });

    // The frame protocol - the transition ticks (render tree, spatial arena,
    // each settling to JS before the frame paints), the demand gate, reuse
    // or rebuild - is flux's `frame::draw`; this bridge supplies its own
    // demand and runs its policy between the phases. The overlay is that
    // demand (see above).
    flux::gui::frame::draw(
      qtx,
      overlay_refresh || overlay_clear,
      render_frame.present_at,
      render_frame.frame,
      |frame| {
        // Demand-driven gate: when nothing requested a frame, skip it entirely
        // (layout, paint, submit, hover refresh - elements only move when a
        // frame is produced, so hover cannot have changed either).
        let Some(frame) = frame else {
          let mut s = stats.borrow_mut();
          s.note_skipped();
          s.record_frame(stats::FramePhases::default());
          s.record_paint(rendertree::composite::PaintStats::default());
          return;
        };
        crate::frame::PRODUCED.with(|c| c.set(true));

        // Push the overlay change ahead of this frame's submit (either path
        // below): the ordered raster channel then applies it to exactly this
        // frame. Built from the figures record_js just sampled; the raster
        // thread retains the list, so nothing is sent while the figures stand.
        if overlay_refresh {
          let text = overlay_text.clone().expect("a refresh has its text");
          let built = {
            let previous = self.overlay_image.borrow();
            overlay::build(
              text.clone(),
              platform,
              atx,
              previous.as_ref(),
              platform.safe_area(),
              platform.display_scale(),
            )
          };
          let (overlay, image) = built.map_or((None, None), |(overlay, image)| (Some(overlay), Some(image)));
          self.overlay_installed.set(overlay.is_some());
          self.overlay_key.set(overlay_key);
          *self.overlay_image.borrow_mut() = image;
          *self.overlay_text.borrow_mut() = text;
          atx.set_overlay(overlay);
        } else if overlay_clear {
          atx.set_overlay(None);
          self.overlay_installed.set(false);
          self.overlay_image.borrow_mut().take();
        }

        // Content damage, then present-only reuse or the build handle: the
        // driver's interlocks (captures, deferred destroys, the window-shader
        // flush) run on whichever path resolves. On reuse, layout, postLayout and
        // hover refresh are skipped too - the tree and window are unchanged. The
        // phases and paint counts are still recorded, as zero: the skip path
        // above does the same, so the smoothed phase figures track every frame
        // the JS thread sees and decay when nothing rebuilds, and the paint walk
        // counts describe this frame (no walk) rather than the last one that had
        // one. A tree that never rebuilds otherwise presents one stale rebuild's
        // cost as a live share of a moving frame period (an app reusing its
        // display list at 60 Hz showed PNT 350%) and its boundary counts as
        // current.
        // What an earlier frame carried over runs in this one's layout phase
        // (`lay_out`), so it is taken up here.
        let mut b = match frame.resume().commit().expect("Failed to submit display list") {
          Commit::Reused { content_changed, damage_px } => {
            let mut s = stats.borrow_mut();
            s.note_reused();
            s.record_frame(stats::FramePhases::default());
            // No paint walk ran; the damage the content writes resolved to
            // is the one paint fact a reused frame has.
            s.record_paint(rendertree::composite::PaintStats { damage_px, ..Default::default() });
            // GPU content presented through the reused display list (a layer
            // write, a shader param, an upload) still changed the picture - a
            // sprite app's every frame is one. Record it, with the render
            // handler as its whole critical path, or the frame window reads
            // `frames: 0` for exactly the apps that animate every frame.
            if content_changed {
              let (region_enters, region_leaves) = atx.spatial().region_traffic();
              self.history.lock().expect("frame history lock poisoned").push(FrameRecord {
                at_ms: crate::frame_history::now_ms(),
                frame: render_frame.frame,
                period_ms: render_frame.period_ms,
                js_ms,
                total_ms: js_ms,
                damage_px,
                raster: atx.raster_counters(),
                targets: atx.target_counters(),
                region_enters,
                region_leaves,
                ..FrameRecord::default()
              });
            }
            return;
          }
          Commit::Build(b) => b,
        };

        let mut phases = stats::FramePhases::default();

        let post = self.lay_out(qtx, &mut b, &mut phases);

        let t = Instant::now();
        let paint_stats = b.paint();
        phases.paint = t.elapsed();

        // Input dispatch happens on event arrival (flux::gui::input::dispatch);
        // here we only re-check hover, since this frame's layout may have moved
        // elements under a stationary pointer.
        let t = Instant::now();
        flux::gui::input::refresh_hover(qtx, input_state.pointers(), input_state.modifiers(), render_frame.input_ms);
        phases.hover = t.elapsed();

        {
          let mut s = stats.borrow_mut();
          s.record_frame(phases);
          // Taken after paint so the counters cover the whole rebuild (paint
          // shapes paragraphs too), plus the writes that led into it.
          let counters = rendertree::counters::take();
          let nodes = flux::gui::tree::node_total(qtx).unwrap_or(0);
          let nodes_added = nodes.saturating_sub(self.last_node_count.replace(nodes));
          s.record_layout_activity(nodes, counters);
          s.record_paint(paint_stats);
          let ms = |d: std::time::Duration| d.as_secs_f32() * 1000.0;
          let (region_enters, region_leaves) = atx.spatial().region_traffic();
          let record = FrameRecord {
            at_ms: crate::frame_history::now_ms(),
            frame: render_frame.frame,
            period_ms: render_frame.period_ms,
            js_ms,
            layout_ms: ms(phases.layout),
            post_ms: ms(phases.post),
            paint_ms: ms(phases.paint),
            hover_ms: ms(phases.hover),
            post_rounds: post.rounds,
            post_stopped: post.stopped,
            total_ms: js_ms + ms(phases.layout + phases.post + phases.paint + phases.hover),
            counters,
            nodes_painted: paint_stats.nodes_painted,
            backdrops_prepainted: paint_stats.backdrops_prepainted,
            snapshot_raster_ms: paint_stats.snapshot_raster_ms,
            damage_px: paint_stats.damage_px,
            raster: atx.raster_counters(),
            targets: atx.target_counters(),
            region_enters,
            region_leaves,
            captures: paint_stats.captures,
          };
          // A frame over its refresh period is jank a human feels; say so through
          // the engine logger (the one the dev server forwards, so get_logs sees
          // it) with the breakdown that names the phase. A frame a snapshot
          // capture stalled says so up front: the readback is the tool's time,
          // not a hitch the app made; so does the engine's first rebuild, whose
          // cost is the load (see first_frame_done), still worth seeing.
          let first_frame = !self.first_frame_done.replace(true);
          if first_frame {
            if let Some(report) = &self.on_first_frame {
              report();
            }
          }
          if record.total_ms > record.period_ms && record.period_ms > 0.0 {
            let due = self.last_slow_warn.get().is_none_or(|t| t.elapsed() >= SLOW_WARN_INTERVAL);
            if due {
              self.last_slow_warn.set(Some(Instant::now()));
              let cause = if record.captures > 0 {
                format!(" - {} snapshot capture(s) in the paint, tooling time, not the app's", record.captures)
              } else if first_frame {
                " - first frame after load: the first rebuild shapes, decodes and records everything, not steady-state jank".to_string()
              } else {
                String::new()
              };
              qtx.logger().warn(&format!(
              "Slow frame: {:.1} ms (budget {:.1}){}: js {:.1}, layout {:.1}, postLayout {:.1}, paint {:.1}, hover {:.1}; wordShapes {}, measureCalls {}, dirtiedNodes {}, nodesAdded {}, cacheHits {}/{}, nodesPainted {}",
              record.total_ms,
              record.period_ms,
              cause,
              record.js_ms,
              record.layout_ms,
              record.post_ms,
              record.paint_ms,
              record.hover_ms,
              counters.word_shapes,
              counters.measure_calls,
              counters.dirtied,
              nodes_added,
              counters.cache_hits,
              counters.cache_gets,
              paint_stats.nodes_painted,
            ));
            }
          }
          self.history.lock().expect("frame history lock poisoned").push(record);
        }

        b.finish().expect("Failed to submit display list");
      },
    );
  }
}
