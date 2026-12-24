Alloy is the window's scene and its rendering: anvil for 2D paint, a crate
of its own behind the renderer seam in `src/renderer/` (the one module that
names it, see okf/done/renderer-seam.md and okf/done/own-renderer.md); glow
as the single trusted GL path; the rendertree - Alloy's own scene graph with taffy-based
layout (cached), hit testing and pointer routing, damage tracking, and
compositing; and frame timing. It reaches the window, its events, the GL
surface and the devices through ore, the OS layer, and names no SDL type.
Target is cross-platform (Linux, Android, Windows, macOS, iOS), OpenGL ES 3.0 minimum.
GLES is the single backend by design, translated per platform by ANGLE where
no native GL exists; native Vulkan/Metal backends are deliberately out (see
okf/research/graphics-backend-strategy.md before proposing one).

What belongs here is the scene, its rendering and frame timing
(`FrameRelease`, cadence, refresh counting, liveness). Alloy is
facts-based: it reports facts and carries out what the embedder chooses.
Policy is lattice's: the pacing mode, the cadence-hold policy and its
defaults, any choice an embedder could make differently. Anything that reaches
the OS or SDL belongs in ore, even when it serves the window (the root
CLAUDE.md, Projects, has the rule; okf/design/platform-layering.md the
design). Alloy's manifest has no `sdl3`, and the compiler holds that line.
Alloy holds no `cfg(target_os)`, and `scripts/audit.ts` fails on one. Its
EGL code is the same on every platform: it asks for an extension, never
for the platform (`frame_timestamps.rs`, `raster/buffer_age.rs`), loads
libEGL from the places ore names (`ore::gl_surface::egl_library_candidates`)
and reads what a context loss takes with it from ore
(`ore::gl_surface::LOSS_TAKES_DISPLAY`). A platform difference is a fact
ore should report (the camera's `ore::camera::permission_prompts` is the
model).

# Threads and frame loop
Three threads: main blocks in ore's pump (`Platform::wait`) and does frame
bookkeeping, sol-ui runs JS/layout/paint and builds display lists (zero GL),
sol-raster owns the process's single GL context + the renderer and executes
every GL command (see raster.rs). Non-negotiable decisions:
- All GL lives on sol-raster; that is the renderer's GLES contract (one
  context, used only on its creating thread). Context methods marshal into
  RasterCmds over one ordered channel: fire-and-forget for frames/uploads/
  param writes, blocking RPC for creates/compiles/readbacks. Never add GL or
  renderer use anywhere else.
- The main loop blocks in ore's pump, woken by the pump's waker from the
  raster and vsync threads. The old 8ms poll cap was removed; do not
  reintroduce polling. Send-then-wake ordering matters.
- Rendering is demand-driven (frame requests), not free-running.
- Superseded frames drop in interactive mode (load shedding under GPU-bound
  presents). Capture/playback mode draws every frame: exactly one Captured
  per submit is playback's lockstep contract.
- Vsync (swap interval 1) is set on sol-raster; blocking that thread in the
  swap is the point - sol-ui stays free for input and the next frame.

# Coordinate spaces
These are ore's window contract. Mouse events and the safe area are in
logical points, not pixels. Never divide by display_scale (breaks HiDPI).
Only `size_in_pixels` is physical.

# Rendertree
The rendertree must stay engine-independent: no JavaScript or scripting
engine references. Methods take and return native Rust types only.

# Tests
Unit tests live in the single `src/tests/` folder (`src/tests/<module>.rs`),
never inline in source files.

A lib test reads back what the paint walk drew: in a test build a display
list returns its ops through `DisplayList::ops()`, and
`renderer::oplog::placed` places each one in device pixels (anvil's `oplog`
feature, which alloy enables as a dev-dependency only: no cost to a shipped
build). A claim about a shape's ops (its box, its
stroke width, its paint) goes there; pixels and texture draws stay with the
GL tests.

The GL tests are `tests/<name>.rs`, each a `[[test]]` with `harness = false`
in the manifest: it owns `main` (SDL runs on the main thread), opens a
headless platform (`PlatformConfig { headless: true }`) and a stepped app
(`Mode::Stepped`, SDL's offscreen driver; Mesa's software renderer on CI;
`Mode::Run` opens a real window and fails where no display is, as on CI),
checks a real GL context and panics
on a failed check. `cargo test -p alloy --test <name>` runs one. A lib test
whose other half needs pixels shares its name and points at it.
`examples/` holds only what is run and read by eye: demos and diagnostic
probes, never a pass/fail check.
