//! The recurse example (examples/recurse, TSX) as a pure-Rust alloy app: the
//! first on-screen consumer of PointerRouter outside the JS pipeline. 25
//! nested views share one spinning angle, each level scaled 0.9 about its
//! center; hovering a level recolors its rect via router Enter/Leave
//! deliveries; the two-bar button at the bottom-right pauses and resumes the
//! spin via a Down delivery.
//!
//! What it exercises:
//!   - AlloyEvent pointer events map 1:1 onto router::InputEvent; the routed
//!     deliveries come back as plain data to act on (no handler registry).
//!   - EventInterest gating from Rust: the nested views carry ENTER|LEAVE, so
//!     hover deliveries are built for them while unlistened Move/Wheel never
//!     are. The button needs no bits at all: Down/Up always deliver.
//!   - refresh_hover after each presented frame, so the highlight tracks the
//!     rects rotating under a stationary cursor.
//!   - Demand-driven frames: a presented frame's FrameRendered advances the
//!     animation and submits the next; pausing simply stops submitting, and
//!     the idle Ticks keep the frame counter current for resume.
//!
//! Run: cargo run -p alloy --example recurse

use alloy::renderer::prelude::*;
use alloy::renderer::{Color, DisplayListBuilder, ISize};
use alloy::rendertree::composite::paint_phase;
use alloy::rendertree::{
  Damage, ElementKind, EventInterest, InputEvent, PlatformContext, PointerKey, PointerRouter, Rectangle, RenderTree,
  RoutedKind, RoutedPointer, View, Window,
};
use alloy::AlloyEvent;
use ore::input::{Modifiers, PointerType};
use taffy::prelude::{length, Size, Style};
use taffy::style::{AlignItems, JustifyContent, Position};

const SCALE: f32 = 0.9;
const DEPTH: u64 = 25;

const ROOT: u64 = 1;
const BUTTON: u64 = 2;
const BAR_LEFT: u64 = 3;
const BAR_RIGHT: u64 = 4;
// Nesting level i (0 = outermost) is view VIEW0 + 2i with its full-bleed
// rect one past it.
const VIEW0: u64 = 10;

fn view_id(level: u64) -> u64 {
  VIEW0 + 2 * level
}

fn rect_id(level: u64) -> u64 {
  VIEW0 + 2 * level + 1
}

// The level a view id belongs to, if it is one of the nested views.
fn level_of_view(id: u64) -> Option<u64> {
  let last = view_id(DEPTH - 1);
  if id >= VIEW0 && id <= last && (id - VIEW0) % 2 == 0 {
    Some((id - VIEW0) / 2)
  } else {
    None
  }
}

// The TSX shade curve: outer levels dark, inner levels bright.
fn shade(level: u64) -> f32 {
  let depth = (DEPTH - level) as f32;
  1.0 - (0.95 * depth) / DEPTH as f32
}

fn default_color(level: u64) -> Color {
  let d = shade(level);
  Color::new_srgba(d, 0.0, 0.0, 1.0)
}

fn highlight_color(level: u64) -> Color {
  let d = shade(level);
  Color::new_srgba(d, 0.0, d, 1.0)
}

fn styled(tree: &mut RenderTree, id: u64, f: impl FnOnce(&mut Style)) {
  tree.edit(id, |el| {
    f(el.style_mut().expect("layout"));
    Damage::Layout
  });
}

fn write_rect(tree: &mut RenderTree, id: u64, f: impl FnOnce(&mut Rectangle) -> Damage) {
  tree.edit(id, |el| match &mut el.kind {
    ElementKind::Rectangle(r) => f(r),
    _ => panic!("node {id} is not a rect"),
  });
}

fn write_view(tree: &mut RenderTree, id: u64, f: impl FnOnce(&mut View) -> Damage) {
  tree.edit(id, |el| match &mut el.kind {
    ElementKind::View(v) => f(v),
    _ => panic!("node {id} is not a view"),
  });
}

fn write_color(tree: &mut RenderTree, id: u64, color: Color) {
  tree.edit(id, |el| el.kind.paint_mut().expect("paintable kind").set_color(Some(color)));
}

fn build_scene() -> RenderTree {
  let mut tree = RenderTree::new();
  tree.create_node(ROOT, Window::default().with_layout());
  tree.root = Some(ROOT);
  styled(&mut tree, ROOT, |s| {
    s.justify_content = JustifyContent::CENTER;
    s.align_items = AlignItems::CENTER;
  });

  let mut parent = ROOT;
  for level in 0..DEPTH {
    let (vid, rid) = (view_id(level), rect_id(level));
    tree.create_node(vid, View::default().with_layout());
    tree.create_node(rid, Rectangle::default().no_layout());
    tree.insert_node(parent, vid, None).expect("insert");
    tree.insert_node(vid, rid, None).expect("insert");
    write_view(&mut tree, vid, |v| {
      v.set_scale_x(Some(SCALE));
      v.set_scale_y(Some(SCALE))
    });
    write_color(&mut tree, rid, default_color(level));
    // The bits this example runs on: without them the router never builds
    // the hover deliveries (and with only them, moves and wheels stay gated).
    tree.edit(vid, |el| {
      el.set_event_interest(EventInterest(EventInterest::ENTER | EventInterest::LEAVE));
      Damage::None
    });
    parent = vid;
  }

  // Pause button: two rounded bars in an absolutely positioned view. No
  // interest bits: Down deliveries are always built.
  tree.create_node(BUTTON, View::default().with_layout());
  tree.create_node(BAR_LEFT, Rectangle::default().no_layout());
  tree.create_node(BAR_RIGHT, Rectangle::default().no_layout());
  tree.insert_node(ROOT, BUTTON, None).expect("insert");
  tree.insert_node(BUTTON, BAR_LEFT, None).expect("insert");
  tree.insert_node(BUTTON, BAR_RIGHT, None).expect("insert");
  styled(&mut tree, BUTTON, |s| {
    s.position = Position::Absolute;
    s.size = Size { width: length(25.0), height: length(30.0) };
  });
  for (id, x) in [(BAR_LEFT, 0.0), (BAR_RIGHT, 15.0)] {
    write_rect(&mut tree, id, |r| {
      r.set_x(Some(x));
      r.set_w(Some(10.0));
      r.set_h(Some(30.0));
      r.set_radius(Some([10.0; 4]))
    });
    write_color(&mut tree, id, Color::new_srgba(0.93, 0.93, 0.93, 1.0));
  }

  tree
}

// Window-size-dependent styling, the TSX size()/bottom()/right() memos: the
// nested views are squares of the window's short side, their rects rounded
// at a quarter of it, and the button hugs the safe area's bottom-right.
fn apply_window_metrics(tree: &mut RenderTree, w: f32, h: f32, inset_right: f32, inset_bottom: f32) {
  let size = w.min(h);
  for level in 0..DEPTH {
    styled(tree, view_id(level), |s| s.size = Size { width: length(size), height: length(size) });
    write_rect(tree, rect_id(level), |r| r.set_radius(Some([size / 4.0; 4])));
  }
  styled(tree, BUTTON, |s| {
    s.inset.right = length(inset_right.max(10.0));
    s.inset.bottom = length(inset_bottom.max(10.0));
  });
}

// Apply one routed delivery to the scene: hover recolors the level's rect,
// a down on the button path requests a pause/resume toggle. Returns whether
// anything visual changed.
fn handle(tree: &mut RenderTree, ev: &RoutedPointer, toggle: &mut bool) -> bool {
  match ev.kind {
    RoutedKind::Enter | RoutedKind::Leave => {
      let mut changed = false;
      for &id in &ev.targets {
        if let Some(level) = level_of_view(id) {
          let color = if ev.kind == RoutedKind::Enter { highlight_color(level) } else { default_color(level) };
          write_color(tree, rect_id(level), color);
          changed = true;
        }
      }
      changed
    }
    RoutedKind::Down { .. } => {
      if ev.targets.contains(&BUTTON) {
        *toggle = true;
      }
      false
    }
    _ => false,
  }
}

fn main() {
  let platform = ore::platform::Platform::init(ore::platform::PlatformConfig { app_id: "solidrt", headless: false })
    .expect("Failed to initialize the platform");
  let _ = alloy::setup(platform, "Recursion", ISize::new(800, 800), alloy::Mode::Run).run(|ctx, _cmd_tx, event_rx| {
    let platform = PlatformContext::new(Vec::new());
    let mut tree = build_scene();
    let mut router = PointerRouter::default();

    // Animation state, mirroring the TSX example: the angle derives from the
    // presented-frame counter, and resuming grows `offset` by the paused span
    // so the spin continues where it stopped.
    let mut running = true;
    let mut last_frame: u64 = 0;
    let mut offset: u64 = 0;
    let mut pause_start: u64 = 0;

    // Last known mouse position, for the post-frame hover re-check (rects
    // rotate under a stationary cursor). Touch needs none: its hover starts
    // at down and the router synthesizes the final leave at up.
    let mut mouse: Option<(PointerKey, (f32, f32))> = None;
    let mut modifiers = Modifiers::default();

    let mut dirty = false;

    for arrival in event_rx.iter() {
      let mut toggle = false;
      match arrival.event {
        AlloyEvent::Resize { size, safe_area, display_scale } => {
          let (w, h) = (size.width as f32, size.height as f32);
          platform.set_window_size(w, h);
          platform.set_display_scale(display_scale);
          platform.set_safe_area(safe_area);
          apply_window_metrics(&mut tree, w, h, w - safe_area.max_x(), h - safe_area.max_y());
          dirty = true;
        }
        AlloyEvent::PointerMove { pointer_id, pointer_type, x, y, modifiers: m, .. } => {
          modifiers = m;
          if pointer_type == PointerType::Mouse {
            mouse = Some(((pointer_type, pointer_id), (x, y)));
          }
          for ev in router.dispatch(
            &tree,
            InputEvent::PointerMove {
              pointer_id,
              pointer_type,
              x,
              y,
              dx: 0.0,
              dy: 0.0,
              modifiers: m,
              coalesced: Vec::new(),
            },
          ) {
            dirty |= handle(&mut tree, &ev, &mut toggle);
          }
        }
        AlloyEvent::PointerDown { pointer_id, pointer_type, button, x, y, modifiers: m } => {
          modifiers = m;
          if pointer_type == PointerType::Mouse {
            mouse = Some(((pointer_type, pointer_id), (x, y)));
          }
          let input = InputEvent::PointerDown { pointer_id, pointer_type, button, x, y, modifiers: m };
          for ev in router.dispatch(&tree, input) {
            dirty |= handle(&mut tree, &ev, &mut toggle);
          }
        }
        AlloyEvent::PointerUp { pointer_id, pointer_type, button, x, y, modifiers: m } => {
          modifiers = m;
          if pointer_type == PointerType::Mouse {
            mouse = Some(((pointer_type, pointer_id), (x, y)));
          }
          let input = InputEvent::PointerUp { pointer_id, pointer_type, button, x, y, modifiers: m };
          for ev in router.dispatch(&tree, input) {
            dirty |= handle(&mut tree, &ev, &mut toggle);
          }
        }
        AlloyEvent::FrameRendered { frame, .. } => {
          last_frame = frame;
          // Hover re-check against the state the user is seeing: before this
          // frame's rotation edits, exactly the tree as last painted.
          if let Some((key, pos)) = mouse {
            for ev in router.refresh_hover(&tree, vec![(key, pos)], modifiers) {
              dirty |= handle(&mut tree, &ev, &mut toggle);
            }
          }
          if running {
            let angle = ((frame - offset) as f32 / 50.0).to_radians();
            for level in 0..DEPTH {
              write_view(&mut tree, view_id(level), |v| v.set_rotate(Some(angle)));
            }
            dirty = true;
          }
        }
        // Idle ticks flow while paused; tracking them keeps the resume offset
        // exact, like the TSX lastTick.
        AlloyEvent::Tick { frame, .. } => last_frame = frame,
        AlloyEvent::Quit | AlloyEvent::Back => break,
        _ => {}
      }

      if toggle {
        if running {
          running = false;
          pause_start = last_frame;
        } else {
          offset += last_frame - pause_start;
          running = true;
          // Restart the frame chain the pause ended.
          dirty = true;
        }
      }

      if dirty {
        dirty = false;
        let mut builder = DisplayListBuilder::new(None);
        let scale = platform.display_scale();
        builder.scale(scale, scale);
        paint_phase(&mut builder, &mut tree, &platform, &ctx);
        if let Some(dl) = builder.build() {
          if ctx.submit(dl, alloy::PresentDamage::Full, Vec::new(), std::time::Instant::now(), last_frame).is_err() {
            break;
          }
        }
      }
    }
  });
}
