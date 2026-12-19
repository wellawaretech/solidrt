---
title: Backlog triage of 2026-12-19 - gates, lanes, device queues and open decisions
description: Every backlog item of 2026-12-19 classified as ready, decide, investigate, verify or parked, with its lane, the devices it needs and its size; the questions that block the decide items; the first wave of device-free items for parallel agents.
created: 2026-12-19
---

# Backlog triage, 2026-12-19

Every one of the 165 items in okf/backlog/, triaged from its summary, headings and open-question sections (not a full read of every body).

| Gate | Items | Meaning |
|---|---|---|
| ready | 84 | Shaped, nothing to decide. 51 of them need no device at all. |
| decide | 35 | Waits on a question for the maintainer (below). |
| investigate | 18 | Cause unknown; a repro or a measurement comes first. |
| verify | 12 | Code exists; only a read on a platform or device is left. |
| parked | 16 | The item itself says not yet (demand-driven, needs evidence). Not automated. |

## Wave 1: ready, no device (51)

Agents can do these in parallel, one lane per area, each lane in sequence. Within a lane the items share files.

- **3d**: [3d-first-person-reference-frame](../backlog/3d-first-person-reference-frame.md) S; [3d-instance-additive](../backlog/3d-instance-additive.md) M (a bundle of additive parity items); [3d-material-local-varyings](../backlog/3d-material-local-varyings.md) S; [3d-model-loader](../backlog/3d-model-loader.md) L (five independent sub-items); [3d-scene-draw-introspection](../backlog/3d-scene-draw-introspection.md) M; [3d-scene-without-own-target](../backlog/3d-scene-without-own-target.md) M; [splat-order-per-view](../backlog/splat-order-per-view.md) M; [splat-record-loose-ends](../backlog/splat-record-loose-ends.md) S
- **devloop**: [control-api-depth-texture-read](../backlog/control-api-depth-texture-read.md) S; [dev-state-across-reloads](../backlog/dev-state-across-reloads.md) M; [diagnostics-off-raster-queue](../backlog/diagnostics-off-raster-queue.md) M; [headless-live-take-deadlock](../backlog/headless-live-take-deadlock.md) M (mechanism known); [owner-scoped-register-debug](../backlog/owner-scoped-register-debug.md) S; [render-data-and-output-safety](../backlog/render-data-and-output-safety.md) S; [snapshot-diff-helper](../backlog/snapshot-diff-helper.md) S; [watch-settle-asset-write-bursts](../backlog/watch-settle-asset-write-bursts.md) S
- **core**: [app-wide-zoom](../backlog/app-wide-zoom.md) L (shape decided by the policy registry); [onframe-throw-dev-banner](../backlog/onframe-throw-dev-banner.md) S; [segmented-control-strict-read](../backlog/segmented-control-strict-read.md) S; [solid-diagnostics-source-location](../backlog/solid-diagnostics-source-location.md) S; [state-variant-selection](../backlog/state-variant-selection.md) S (after scoped-text-defaults); [window-facts-at-first-render](../backlog/window-facts-at-first-render.md) M
- **flux**: [cursor-prop-decode-test](../backlog/cursor-prop-decode-test.md) S; [isolate-transfer-and-abort](../backlog/isolate-transfer-and-abort.md) M (check rquickjs 0.14 first); [outside-frame-sync-coalescing](../backlog/outside-frame-sync-coalescing.md) M; [pointer-event-interest-mask](../backlog/pointer-event-interest-mask.md) M; [position-property-special-case](../backlog/position-property-special-case.md) S; [url-global](../backlog/url-global.md) S
- **2d**: [2d-atlas-runtime-packing](../backlog/2d-atlas-runtime-packing.md) M (needs a sub-rect texture upload in core first); [2d-layer-views-additive](../backlog/2d-layer-views-additive.md) M (three additive steps on the view contract); [2d-skeletal-sprites](../backlog/2d-skeletal-sprites.md) L (after the native clip evaluator lands); [2d-sprite-layer-view-relative-records](../backlog/2d-sprite-layer-view-relative-records.md) M (decided 2026-11-07)
- **release**: [icon-svg-rasterization](../backlog/icon-svg-rasterization.md) S; [release-example-parity-check](../backlog/release-example-parity-check.md) S; [release-readiness-checks](../backlog/release-readiness-checks.md) M; [website-build-in-ci](../backlog/website-build-in-ci.md) S
- **renderer**: [gpu-depth-func](../backlog/gpu-depth-func.md) S; [gradient-color-transition](../backlog/gradient-color-transition.md) S; [texture-tile-mode](../backlog/texture-tile-mode.md) S
- **text**: [rich-text-editor](../backlog/rich-text-editor.md) M (inline atoms, list markers); [text-bidi](../backlog/text-bidi.md) L; [text-line-breaking-quality](../backlog/text-line-breaking-quality.md) L
- **cli**: [detached-nesting-static-check](../backlog/detached-nesting-static-check.md) S; [flux-import-attributes](../backlog/flux-import-attributes.md) M
- **runtime**: [module-feature-flags](../backlog/module-feature-flags.md) L (decided 2026-10-12; staged); [runtime-optimization](../backlog/runtime-optimization.md) M (starts with a size audit)
- **router**: [router-link-parent-stack](../backlog/router-link-parent-stack.md) S; [router-per-entry-retention](../backlog/router-per-entry-retention.md) M
- **docs**: [core-docs-generated-props](../backlog/core-docs-generated-props.md) M
- **pacing**: [frame-driver-pacing-contract](../backlog/frame-driver-pacing-contract.md) M (stage 1: the synthetic vsync harness)
- **svg**: [parse-svg-tree](../backlog/parse-svg-tree.md) M

## Decisions for you (35)

### Has a plan and a recommendation: one "yes to all" unblocks 11

- [app-runtime-config](../backlog/app-runtime-config.md): JS stack size leaves the app surface (rec: yes); flat keys, not an `engine` group (rec: flat).
- [app-storage-vendor-path](../backlog/app-storage-vendor-path.md): The player's data folder is `com.solidrt.player` (confirm).
- [check-honors-project-entry](../backlog/check-honors-project-entry.md): A missing entry is an error only when package.json has a `solidrt` key, else skipped (proposed).
- [create-query-editable-lists](../backlog/create-query-editable-lists.md): Docs-only: `createQuery` gets no `key` option before the freeze (confirm).
- [dev-prod-validation-policy](../backlog/dev-prod-validation-policy.md): Narrow the CLAUDE.md rule to "where an ignore is defined" (rec); `sol run` honours `validation: "warn"` (rec: yes).
- [flex-automatic-minimum-default](../backlog/flex-automatic-minimum-default.md): Take the in-place long-word split (the one visible change) or keep word-width minimums; a dev warning for `pinned`, or the tree field only.
- [font-styles-share-one-atlas](../backlog/font-styles-share-one-atlas.md): One `fallback` for every style now, per-style later if asked (rec).
- [headless-color-math](../backlog/headless-color-math.md): The new crate edge forge -> anvil (rec), or a small leaf crate for the three.
- [pixel-snap-scroll-and-js-motion](../backlog/pixel-snap-scroll-and-js-motion.md): Your look on a 1x/1.5x fling decides scroll rounding, not a threshold (agree?); `"follow"` as a bare string (rec).
- [scoped-text-defaults](../backlog/scoped-text-defaults.md): The components `Window` provides theme text defaults (rec: yes, a visible change); components `Text` reads `textDefaults().color` (rec: yes).
- [text-decoration-rest](../backlog/text-decoration-rest.md): Decoration props cascade through spans (rec); RichTextEditor draws `strike` as line-through in the same change (rec: yes).

### Open questions (24)

- [3d-low-end-gpu-performance](../backlog/3d-low-end-gpu-performance.md): The render-scale default for a low-end GPU class (a runtime policy: what device fact picks it).
- [android-auto-parked-games](../backlog/android-auto-parked-games.md): The package.json config names (`category`, `car`); the rest is a DHU spike.
- [android-per-app-libraries](../backlog/android-per-app-libraries.md): How per-app Java libraries and per-app config (a Firebase project) reach the stock APK, and what that may cost each app.
- [android-tv-play-distribution](../backlog/android-tv-play-distribution.md): Should pack derive a TV banner (icon plus display name; needs a text rasterizer at pack time)?
- [asset-build-stage](../backlog/asset-build-stage.md): The build stage's design: how an app names a baked file. Blocks compressed textures outside a model.
- [avif-decode](../backlog/avif-decode.md): Accept dav1d as a C system dependency (dependency policy)?
- [fetch-cache-out-of-forge](../backlog/fetch-cache-out-of-forge.md): Should the cache mechanism follow the policy out of forge, and which of the three shapes?
- [flux-audio-headless](../backlog/flux-audio-headless.md): May an isolate play sound (its own mixer and device), or share the main thread's mixer through a handle?
- [gpu-compressed-textures](../backlog/gpu-compressed-textures.md): Where THIRD-PARTY-NOTICES goes per pack output form; which Sponza asset the size figures use (asked 2026-09-29, unanswered).
- [haptic-waveforms](../backlog/haptic-waveforms.md): Repeat semantics (the item's first decision).
- [ios-target](../backlog/ios-target.md): Dev player distribution (each developer signs their own, or TestFlight); the iOS pump wait (with the pacer question); macOS/Windows onto ore's ANGLE path later.
- [isolate-memory-limit-ends-child](../backlog/isolate-memory-limit-ends-child.md): Is every refused allocation fatal; a reserve beyond the limit; does the embedder's `memory_limit` get the same rule?
- [live-video-link-adaptation](../backlog/live-video-link-adaptation.md): The control channel: part of `record`/`open`, or the app's to wire?
- [mcp-multi-client-ergonomics](../backlog/mcp-multi-client-ergonomics.md): Not shaped yet: what broadcast and the form-factor signal should look like.
- [mdns-discovery](../backlog/mdns-discovery.md): Worth a spike at all, next to tickets and recents? It may be a dead end.
- [p2p-relay-across-nats](../backlog/p2p-relay-across-nats.md): Does anyone need it yet; should `sol run` serve a relay; fail fast with `paths: "relay"`?
- [production-diagnostics-surface](../backlog/production-diagnostics-surface.md): Which production consumer carries the counters into field reports?
- [remote-control-input-device](../backlog/remote-control-input-device.md): Tell the remote apart from other pads, or sum all pads as the contract?
- [splat-large-worlds](../backlog/splat-large-worlds.md): The cross-cloud sort (marked as needing discussion).
- [splat-overdraw-fill](../backlog/splat-overdraw-fill.md): Which quality trades to take; wants your side-by-side look.
- [text-zoom-distance-field](../backlog/text-zoom-distance-field.md): The design: who picks the cell kind, where "large" starts, the switch without a jump.
- [vr-openxr](../backlog/vr-openxr.md): Desktop runtime (Monado plus our own EGL session type, close to the no-reaching-beneath rule); Monado from the AUR; which Android loader.
- [webview](../backlog/webview.md): What apps need it for (lane 0/1/2); must it work on Wayland; TV focus handoff.
- [xdg-storage-layout](../backlog/xdg-storage-layout.md): Which option; does the runtime take part; migration of `~/.solidrt/`.

## Device queue

Every non-parked item that needs something other than the Linux desktop, by device. "look" means a picture needs your eyes; it rides along with the device session.

- **tablet** (22): [3d-environment-additive](../backlog/3d-environment-additive.md) [ready], [3d-low-end-gpu-performance](../backlog/3d-low-end-gpu-performance.md) [decide], [android-dev-server-persistence](../backlog/android-dev-server-persistence.md) [ready], [android-first-query-after-launch-times-out](../backlog/android-first-query-after-launch-times-out.md) [investigate], [android-keyboard-capability](../backlog/android-keyboard-capability.md) [ready], [android-keyboard-inset-zero](../backlog/android-keyboard-inset-zero.md) [investigate], [android-query-stall-after-picker](../backlog/android-query-stall-after-picker.md) [investigate], [android-r8-library-shrink](../backlog/android-r8-library-shrink.md) [ready], [android-resize-frame-delay](../backlog/android-resize-frame-delay.md) [investigate], [background-entry-dev-loop](../backlog/background-entry-dev-loop.md) [ready], [context-recovery-3d-scene-black](../backlog/context-recovery-3d-scene-black.md) [investigate], [gpu-compressed-textures](../backlog/gpu-compressed-textures.md) [decide], [p2p-ticket-default-route-on-android](../backlog/p2p-ticket-default-route-on-android.md) [verify], [pacing-budget-samples-swap-throttle](../backlog/pacing-budget-samples-swap-throttle.md) [ready], [parse-svg-clip-path](../backlog/parse-svg-clip-path.md) [ready], [plane-adaptive-fence-wait](../backlog/plane-adaptive-fence-wait.md) [ready], [pointer-position-filtering](../backlog/pointer-position-filtering.md) [investigate], [remote-client-logs](../backlog/remote-client-logs.md) [ready], [spatial-cull-pass-per-sink-cost](../backlog/spatial-cull-pass-per-sink-cost.md) [ready], [stats-present-interval-jank](../backlog/stats-present-interval-jank.md) [verify], [stats-window-frames-zero](../backlog/stats-window-frames-zero.md) [investigate], [text-selection-touch-word](../backlog/text-selection-touch-word.md) [ready]
- **TV** (15): [2d-tile-world-frame-hitches](../backlog/2d-tile-world-frame-hitches.md) [verify], [3d-environment-additive](../backlog/3d-environment-additive.md) [ready], [3d-low-end-gpu-performance](../backlog/3d-low-end-gpu-performance.md) [decide], [android-tv-dialog-stub](../backlog/android-tv-dialog-stub.md) [ready], [android-tv-play-distribution](../backlog/android-tv-play-distribution.md) [decide], [anvil-texture-and-mask-blur-reads](../backlog/anvil-texture-and-mask-blur-reads.md) [verify], [app-icons](../backlog/app-icons.md) [ready], [audio-unification-followups](../backlog/audio-unification-followups.md) [ready], [file-dialogs-no-picker-device](../backlog/file-dialogs-no-picker-device.md) [verify], [live-texture-content-damage](../backlog/live-texture-content-damage.md) [ready], [physical-display-density](../backlog/physical-display-density.md) [verify], [plane-adaptive-fence-wait](../backlog/plane-adaptive-fence-wait.md) [ready], [polyline-points-write-cost](../backlog/polyline-points-write-cost.md) [investigate], [remote-control-input-device](../backlog/remote-control-input-device.md) [decide], [text-zoom-distance-field](../backlog/text-zoom-distance-field.md) [decide]
- **Pixel** (15): [android-auto-parked-games](../backlog/android-auto-parked-games.md) [decide], [android-caster-reload-teardown](../backlog/android-caster-reload-teardown.md) [investigate], [anvil-texture-and-mask-blur-reads](../backlog/anvil-texture-and-mask-blur-reads.md) [verify], [camera-frame-tap](../backlog/camera-frame-tap.md) [ready], [gpu-compressed-mutable-textures](../backlog/gpu-compressed-mutable-textures.md) [ready], [haptic-waveforms](../backlog/haptic-waveforms.md) [decide], [haptics-at-present](../backlog/haptics-at-present.md) [investigate], [live-video-link-adaptation](../backlog/live-video-link-adaptation.md) [decide], [location-module](../backlog/location-module.md) [ready], [mcp-multi-client-ergonomics](../backlog/mcp-multi-client-ergonomics.md) [decide], [mediacodec-vp9-bitrate-undershoot](../backlog/mediacodec-vp9-bitrate-undershoot.md) [investigate], [p2p-ticket-default-route-on-android](../backlog/p2p-ticket-default-route-on-android.md) [verify], [splat-large-worlds](../backlog/splat-large-worlds.md) [decide], [splat-overdraw-fill](../backlog/splat-overdraw-fill.md) [decide], [text-zoom-distance-field](../backlog/text-zoom-distance-field.md) [decide]
- **Mac** (16): [app-icons](../backlog/app-icons.md) [ready], [app-storage-vendor-path](../backlog/app-storage-vendor-path.md) [decide], [clipboard-image-windows-bitmap](../backlog/clipboard-image-windows-bitmap.md) [verify], [deep-links](../backlog/deep-links.md) [ready], [desktop-widget-window](../backlog/desktop-widget-window.md) [ready], [gpu-system-attribution](../backlog/gpu-system-attribution.md) [ready], [ios-target](../backlog/ios-target.md) [decide], [live-player-tests-virtual-clock](../backlog/live-player-tests-virtual-clock.md) [ready], [location-module](../backlog/location-module.md) [ready], [macos-renderer-read](../backlog/macos-renderer-read.md) [verify], [make-goals-and-dist-profile](../backlog/make-goals-and-dist-profile.md) [verify], [ore-pump-macos-windows-verification](../backlog/ore-pump-macos-windows-verification.md) [verify], [packed-exe-signable-container](../backlog/packed-exe-signable-container.md) [ready], [playback-headless-angle](../backlog/playback-headless-angle.md) [verify], [reduce-motion-preference](../backlog/reduce-motion-preference.md) [ready], [stats-present-interval-jank](../backlog/stats-present-interval-jank.md) [verify]
- **Windows** (15): [anvil-texture-and-mask-blur-reads](../backlog/anvil-texture-and-mask-blur-reads.md) [verify], [app-icons](../backlog/app-icons.md) [ready], [app-storage-vendor-path](../backlog/app-storage-vendor-path.md) [decide], [clipboard-image-windows-bitmap](../backlog/clipboard-image-windows-bitmap.md) [verify], [desktop-widget-window](../backlog/desktop-widget-window.md) [ready], [gpu-compressed-textures](../backlog/gpu-compressed-textures.md) [decide], [gpu-system-attribution](../backlog/gpu-system-attribution.md) [ready], [location-module](../backlog/location-module.md) [ready], [mcp-interaction-perf-visibility](../backlog/mcp-interaction-perf-visibility.md) [investigate], [ore-pump-macos-windows-verification](../backlog/ore-pump-macos-windows-verification.md) [verify], [packed-exe-signable-container](../backlog/packed-exe-signable-container.md) [ready], [playback-headless-angle](../backlog/playback-headless-angle.md) [verify], [reduce-motion-preference](../backlog/reduce-motion-preference.md) [ready], [stats-present-interval-jank](../backlog/stats-present-interval-jank.md) [verify], [tty-repl-platform-runs](../backlog/tty-repl-platform-runs.md) [verify]
- **look** (13): [3d-light-size-specular](../backlog/3d-light-size-specular.md) [ready], [3d-shadow-contact-leak](../backlog/3d-shadow-contact-leak.md) [ready], [anvil-texture-and-mask-blur-reads](../backlog/anvil-texture-and-mask-blur-reads.md) [verify], [app-icons](../backlog/app-icons.md) [ready], [color-glyph-cells](../backlog/color-glyph-cells.md) [ready], [desktop-widget-window](../backlog/desktop-widget-window.md) [ready], [divider-caret-device-pixels](../backlog/divider-caret-device-pixels.md) [ready], [hidpi-cursors-from-svg](../backlog/hidpi-cursors-from-svg.md) [ready], [macos-renderer-read](../backlog/macos-renderer-read.md) [verify], [pixel-snap-scroll-and-js-motion](../backlog/pixel-snap-scroll-and-js-motion.md) [decide], [splat-overdraw-fill](../backlog/splat-overdraw-fill.md) [decide], [text-label-centering](../backlog/text-label-centering.md) [ready], [text-zoom-distance-field](../backlog/text-zoom-distance-field.md) [decide]
- **DHU** (1): [android-auto-parked-games](../backlog/android-auto-parked-games.md) [decide]
- **emulator** (2): [android-panic-exit-aborts](../backlog/android-panic-exit-aborts.md) [investigate], [go-client-emulator-launch-crash](../backlog/go-client-emulator-launch-crash.md) [investigate]
- **gamepad** (1): [gamepad-haptics](../backlog/gamepad-haptics.md) [ready]
- **all devices** (1): [gpu-driver-faults](../backlog/gpu-driver-faults.md) [ready]
- **Android** (2): [make-goals-and-dist-profile](../backlog/make-goals-and-dist-profile.md) [verify], [tty-repl-platform-runs](../backlog/tty-repl-platform-runs.md) [verify]
- **two networks** (1): [p2p-relay-across-nats](../backlog/p2p-relay-across-nats.md) [decide]
- **Play Console** (1): [play-store-aab](../backlog/play-store-aab.md) [ready]
- **CI** (1): [test-window-size-flaky](../backlog/test-window-size-flaky.md) [investigate]
- **headset** (1): [vr-openxr](../backlog/vr-openxr.md) [decide]

## Investigations (18)

- [android-caster-reload-teardown](../backlog/android-caster-reload-teardown.md): Pixel; cause not pinned down
- [android-first-query-after-launch-times-out](../backlog/android-first-query-after-launch-times-out.md): tablet; 2 of 11 launches; cause not found
- [android-keyboard-inset-zero](../backlog/android-keyboard-inset-zero.md): tablet
- [android-panic-exit-aborts](../backlog/android-panic-exit-aborts.md): emulator; mechanism is inference
- [android-query-stall-after-picker](../backlog/android-query-stall-after-picker.md): tablet; seen twice; cause not found
- [android-resize-frame-delay](../backlog/android-resize-frame-delay.md): tablet
- [context-recovery-3d-scene-black](../backlog/context-recovery-3d-scene-black.md): tablet
- [go-client-emulator-launch-crash](../backlog/go-client-emulator-launch-crash.md): emulator
- [haptics-at-present](../backlog/haptics-at-present.md): Pixel; measure call-to-actuator latency first
- [mcp-interaction-perf-visibility](../backlog/mcp-interaction-perf-visibility.md): Windows; the idle rasterQueue reading
- [mediacodec-vp9-bitrate-undershoot](../backlog/mediacodec-vp9-bitrate-undershoot.md): Pixel
- [player-headless-render-exits](../backlog/player-headless-render-exits.md): desktop
- [pointer-position-filtering](../backlog/pointer-position-filtering.md): tablet
- [polyline-points-write-cost](../backlog/polyline-points-write-cost.md): TV; profile first
- [snapshot-outside-window-empty](../backlog/snapshot-outside-window-empty.md): desktop; repro and a test first
- [stats-window-frames-zero](../backlog/stats-window-frames-zero.md): tablet; not reproduced
- [test-window-size-flaky](../backlog/test-window-size-flaky.md): CI
- [text-multi-child-replacement](../backlog/text-multi-child-replacement.md): desktop; repro first

## Parked (16)

- [adaptive-present-fence-depth](../backlog/adaptive-present-fence-depth.md): fallback design only if drag latency shows
- [angle-present-fence-pacing](../backlog/angle-present-fence-pacing.md): do not build without evidence; Mac fence read open
- [demo-identity-per-demo](../backlog/demo-identity-per-demo.md): only when a package gets a second demo
- [desktop-msaa-8x](../backlog/desktop-msaa-8x.md): parked 2026-08-27; one constant if wanted
- [ffi-write-batching](../backlog/ffi-write-batching.md): stage 1 measured and dropped; gate moved away
- [gpu-pipeline-blend-modes](../backlog/gpu-pipeline-blend-modes.md): demand-driven
- [gpu-stream-buffers](../backlog/gpu-stream-buffers.md): lost to the lease; needs a justification
- [gpu-target-damage](../backlog/gpu-target-damage.md): build none until a consumer exists
- [native-jsx-compiler](../backlog/native-jsx-compiler.md): has its own "when to pick this up"
- [presentation-feedback](../backlog/presentation-feedback.md): built per platform when a read asks
- [reload-drain-raster-queue](../backlog/reload-drain-raster-queue.md): deferred on purpose
- [runtime-sourcemap-remap](../backlog/runtime-sourcemap-remap.md): explicitly not unless server remap fails
- [shader-input-content-change-rebuilds](../backlog/shader-input-content-change-rebuilds.md): revisit when it shows in paintMs
- [shared-config-constants](../backlog/shared-config-constants.md): collects sites until designed
- [texture-upload-leases](../backlog/texture-upload-leases.md): its urgent consumer left
- [video-playback](../backlog/video-playback.md): not fixed while punch-through runs

## Full table

| Item | Lane | Gate | Needs | Size | Note |
|---|---|---|---|---|---|
| [2d-atlas-runtime-packing](../backlog/2d-atlas-runtime-packing.md) | 2d | ready | - | M | needs a sub-rect texture upload in core first |
| [2d-layer-views-additive](../backlog/2d-layer-views-additive.md) | 2d | ready | - | M | three additive steps on the view contract |
| [2d-skeletal-sprites](../backlog/2d-skeletal-sprites.md) | 2d | ready | - | L | after the native clip evaluator lands |
| [2d-sprite-layer-view-relative-records](../backlog/2d-sprite-layer-view-relative-records.md) | 2d | ready | - | M | decided 2026-11-07 |
| [2d-tile-world-frame-hitches](../backlog/2d-tile-world-frame-hitches.md) | 2d | verify | TV | S | fix built; TV read and the startup burst remain |
| [3d-environment-additive](../backlog/3d-environment-additive.md) | 3d | ready | tablet, TV | L | a bundle; split on pickup; probe cost on low-end |
| [3d-first-person-reference-frame](../backlog/3d-first-person-reference-frame.md) | 3d | ready | - | S |  |
| [3d-instance-additive](../backlog/3d-instance-additive.md) | 3d | ready | - | M | a bundle of additive parity items |
| [3d-light-size-specular](../backlog/3d-light-size-specular.md) | 3d | ready | look | S |  |
| [3d-low-end-gpu-performance](../backlog/3d-low-end-gpu-performance.md) | 3d | decide | tablet, TV | M | render-scale default is a runtime policy |
| [3d-material-local-varyings](../backlog/3d-material-local-varyings.md) | 3d | ready | - | S |  |
| [3d-model-loader](../backlog/3d-model-loader.md) | 3d | ready | - | L | five independent sub-items |
| [3d-scene-draw-introspection](../backlog/3d-scene-draw-introspection.md) | 3d | ready | - | M |  |
| [3d-scene-without-own-target](../backlog/3d-scene-without-own-target.md) | 3d | ready | - | M |  |
| [3d-shadow-contact-leak](../backlog/3d-shadow-contact-leak.md) | 3d | ready | look | S |  |
| [gpu-compressed-textures](../backlog/gpu-compressed-textures.md) | 3d | decide | tablet, Windows | L | two questions; waits on asset-build-stage |
| [splat-large-worlds](../backlog/splat-large-worlds.md) | 3d | decide | Pixel | L | the cross-cloud sort |
| [splat-order-per-view](../backlog/splat-order-per-view.md) | 3d | ready | - | M |  |
| [splat-overdraw-fill](../backlog/splat-overdraw-fill.md) | 3d | decide | Pixel, look | M | quality trades, side by side |
| [splat-record-loose-ends](../backlog/splat-record-loose-ends.md) | 3d | ready | - | S |  |
| [android-caster-reload-teardown](../backlog/android-caster-reload-teardown.md) | android | investigate | Pixel | M | cause not pinned down |
| [android-first-query-after-launch-times-out](../backlog/android-first-query-after-launch-times-out.md) | android | investigate | tablet | M | 2 of 11 launches; cause not found |
| [android-keyboard-capability](../backlog/android-keyboard-capability.md) | android | ready | tablet | S |  |
| [android-keyboard-inset-zero](../backlog/android-keyboard-inset-zero.md) | android | investigate | tablet | S |  |
| [android-panic-exit-aborts](../backlog/android-panic-exit-aborts.md) | android | investigate | emulator | M | mechanism is inference |
| [android-query-stall-after-picker](../backlog/android-query-stall-after-picker.md) | android | investigate | tablet | M | seen twice; cause not found |
| [android-resize-frame-delay](../backlog/android-resize-frame-delay.md) | android | investigate | tablet | M |  |
| [android-tv-dialog-stub](../backlog/android-tv-dialog-stub.md) | android | ready | TV | S |  |
| [file-dialogs-no-picker-device](../backlog/file-dialogs-no-picker-device.md) | android | verify | TV | S | built, not seen on such a device |
| [go-client-emulator-launch-crash](../backlog/go-client-emulator-launch-crash.md) | android | investigate | emulator | M |  |
| [mediacodec-vp9-bitrate-undershoot](../backlog/mediacodec-vp9-bitrate-undershoot.md) | android | investigate | Pixel | S |  |
| [remote-control-input-device](../backlog/remote-control-input-device.md) | android | decide | TV | M |  |
| [asset-build-stage](../backlog/asset-build-stage.md) | cli | decide | - | L | needs a design; blocks gpu-compressed-textures |
| [check-honors-project-entry](../backlog/check-honors-project-entry.md) | cli | decide | - | S | one question with a recommendation |
| [demo-identity-per-demo](../backlog/demo-identity-per-demo.md) | cli | parked | - | S | only when a package gets a second demo |
| [detached-nesting-static-check](../backlog/detached-nesting-static-check.md) | cli | ready | - | S |  |
| [flux-import-attributes](../backlog/flux-import-attributes.md) | cli | ready | - | M |  |
| [native-jsx-compiler](../backlog/native-jsx-compiler.md) | cli | parked | - | L | has its own "when to pick this up" |
| [app-runtime-config](../backlog/app-runtime-config.md) | config | decide | - | M | planned; two questions with recommendations |
| [app-storage-vendor-path](../backlog/app-storage-vendor-path.md) | config | decide | Mac, Windows | M | planned; one question |
| [dev-prod-validation-policy](../backlog/dev-prod-validation-policy.md) | config | decide | - | L | planned; changes a CLAUDE.md rule |
| [shared-config-constants](../backlog/shared-config-constants.md) | config | parked | - | S | collects sites until designed |
| [app-wide-zoom](../backlog/app-wide-zoom.md) | core | ready | - | L | shape decided by the policy registry |
| [create-query-editable-lists](../backlog/create-query-editable-lists.md) | core | decide | - | S | confirm docs-only |
| [onframe-throw-dev-banner](../backlog/onframe-throw-dev-banner.md) | core | ready | - | S |  |
| [scoped-text-defaults](../backlog/scoped-text-defaults.md) | core | decide | - | M | planned; two questions, visible change |
| [segmented-control-strict-read](../backlog/segmented-control-strict-read.md) | core | ready | - | S |  |
| [solid-diagnostics-source-location](../backlog/solid-diagnostics-source-location.md) | core | ready | - | S |  |
| [state-variant-selection](../backlog/state-variant-selection.md) | core | ready | - | S | after scoped-text-defaults |
| [window-facts-at-first-render](../backlog/window-facts-at-first-render.md) | core | ready | - | M |  |
| [clipboard-image-windows-bitmap](../backlog/clipboard-image-windows-bitmap.md) | desktop | verify | Windows, Mac | S | compiled, never run |
| [desktop-widget-window](../backlog/desktop-widget-window.md) | desktop | ready | Mac, Windows, look | L |  |
| [gamepad-haptics](../backlog/gamepad-haptics.md) | desktop | ready | gamepad | S | someone holds the pad |
| [hidpi-cursors-from-svg](../backlog/hidpi-cursors-from-svg.md) | desktop | ready | look | S |  |
| [ore-pump-macos-windows-verification](../backlog/ore-pump-macos-windows-verification.md) | desktop | verify | Mac, Windows | M |  |
| [playback-headless-angle](../backlog/playback-headless-angle.md) | desktop | verify | Windows, Mac | S | a non-interactive Windows session |
| [tty-repl-platform-runs](../backlog/tty-repl-platform-runs.md) | desktop | verify | Windows, Android | S |  |
| [android-dev-server-persistence](../backlog/android-dev-server-persistence.md) | devloop | ready | tablet | S |  |
| [background-entry-dev-loop](../backlog/background-entry-dev-loop.md) | devloop | ready | tablet | L |  |
| [control-api-depth-texture-read](../backlog/control-api-depth-texture-read.md) | devloop | ready | - | S |  |
| [dev-state-across-reloads](../backlog/dev-state-across-reloads.md) | devloop | ready | - | M |  |
| [diagnostics-off-raster-queue](../backlog/diagnostics-off-raster-queue.md) | devloop | ready | - | M |  |
| [headless-live-take-deadlock](../backlog/headless-live-take-deadlock.md) | devloop | ready | - | M | mechanism known |
| [mcp-interaction-perf-visibility](../backlog/mcp-interaction-perf-visibility.md) | devloop | investigate | Windows | S | the idle rasterQueue reading |
| [mcp-multi-client-ergonomics](../backlog/mcp-multi-client-ergonomics.md) | devloop | decide | Pixel | M | not yet shaped |
| [mdns-discovery](../backlog/mdns-discovery.md) | devloop | decide | - | M | may be a dead end |
| [owner-scoped-register-debug](../backlog/owner-scoped-register-debug.md) | devloop | ready | - | S |  |
| [player-headless-render-exits](../backlog/player-headless-render-exits.md) | devloop | investigate | - | S |  |
| [reload-drain-raster-queue](../backlog/reload-drain-raster-queue.md) | devloop | parked | - | S | deferred on purpose |
| [remote-client-logs](../backlog/remote-client-logs.md) | devloop | ready | tablet | M |  |
| [render-data-and-output-safety](../backlog/render-data-and-output-safety.md) | devloop | ready | - | S |  |
| [runtime-sourcemap-remap](../backlog/runtime-sourcemap-remap.md) | devloop | parked | - | M | explicitly not unless server remap fails |
| [snapshot-diff-helper](../backlog/snapshot-diff-helper.md) | devloop | ready | - | S |  |
| [test-window-size-flaky](../backlog/test-window-size-flaky.md) | devloop | investigate | CI | S |  |
| [watch-settle-asset-write-bursts](../backlog/watch-settle-asset-write-bursts.md) | devloop | ready | - | S |  |
| [xdg-storage-layout](../backlog/xdg-storage-layout.md) | devloop | decide | - | M |  |
| [core-docs-generated-props](../backlog/core-docs-generated-props.md) | docs | ready | - | M |  |
| [gpu-system-attribution](../backlog/gpu-system-attribution.md) | docs | ready | Mac, Windows | S | a recipe, not an engine feature |
| [cursor-prop-decode-test](../backlog/cursor-prop-decode-test.md) | flux | ready | - | S |  |
| [fetch-cache-out-of-forge](../backlog/fetch-cache-out-of-forge.md) | flux | decide | - | M |  |
| [ffi-write-batching](../backlog/ffi-write-batching.md) | flux | parked | - | L | stage 1 measured and dropped; gate moved away |
| [headless-color-math](../backlog/headless-color-math.md) | flux | decide | - | M | planned; one question (crate edge) |
| [isolate-memory-limit-ends-child](../backlog/isolate-memory-limit-ends-child.md) | flux | decide | - | M | three decisions |
| [isolate-transfer-and-abort](../backlog/isolate-transfer-and-abort.md) | flux | ready | - | M | check rquickjs 0.14 first |
| [outside-frame-sync-coalescing](../backlog/outside-frame-sync-coalescing.md) | flux | ready | - | M |  |
| [pointer-event-interest-mask](../backlog/pointer-event-interest-mask.md) | flux | ready | - | M |  |
| [polyline-points-write-cost](../backlog/polyline-points-write-cost.md) | flux | investigate | TV | M | profile first |
| [position-property-special-case](../backlog/position-property-special-case.md) | flux | ready | - | S |  |
| [production-diagnostics-surface](../backlog/production-diagnostics-surface.md) | flux | decide | - | M | which production consumer |
| [url-global](../backlog/url-global.md) | flux | ready | - | S |  |
| [pointer-position-filtering](../backlog/pointer-position-filtering.md) | input | investigate | tablet | S |  |
| [ios-target](../backlog/ios-target.md) | ios | decide | Mac | L | in progress; three open questions |
| [divider-caret-device-pixels](../backlog/divider-caret-device-pixels.md) | layout | ready | look | M | look at 1.5x |
| [flex-automatic-minimum-default](../backlog/flex-automatic-minimum-default.md) | layout | decide | - | M | planned; two questions |
| [pixel-snap-scroll-and-js-motion](../backlog/pixel-snap-scroll-and-js-motion.md) | layout | decide | look | M | planned; your look decides |
| [audio-unification-followups](../backlog/audio-unification-followups.md) | media | ready | TV | L | a bundle; split on pickup |
| [avif-decode](../backlog/avif-decode.md) | media | decide | - | M | new C dependency (dav1d) |
| [camera-frame-tap](../backlog/camera-frame-tap.md) | media | ready | Pixel | L | open: nothing |
| [flux-audio-headless](../backlog/flux-audio-headless.md) | media | decide | - | M |  |
| [live-player-tests-virtual-clock](../backlog/live-player-tests-virtual-clock.md) | media | ready | Mac | M |  |
| [live-video-link-adaptation](../backlog/live-video-link-adaptation.md) | media | decide | Pixel | M |  |
| [video-playback](../backlog/video-playback.md) | media | parked | TV | L | not fixed while punch-through runs |
| [p2p-relay-across-nats](../backlog/p2p-relay-across-nats.md) | net | decide | two networks | M | does anyone need it yet |
| [p2p-ticket-default-route-on-android](../backlog/p2p-ticket-default-route-on-android.md) | net | verify | Pixel, tablet | S |  |
| [adaptive-present-fence-depth](../backlog/adaptive-present-fence-depth.md) | pacing | parked | - | M | fallback design only if drag latency shows |
| [angle-present-fence-pacing](../backlog/angle-present-fence-pacing.md) | pacing | parked | Mac | S | do not build without evidence; Mac fence read open |
| [frame-driver-pacing-contract](../backlog/frame-driver-pacing-contract.md) | pacing | ready | - | M | stage 1: the synthetic vsync harness |
| [pacing-budget-samples-swap-throttle](../backlog/pacing-budget-samples-swap-throttle.md) | pacing | ready | tablet | M |  |
| [plane-adaptive-fence-wait](../backlog/plane-adaptive-fence-wait.md) | pacing | ready | tablet, TV | S |  |
| [presentation-feedback](../backlog/presentation-feedback.md) | pacing | parked | - | L | built per platform when a read asks |
| [stats-present-interval-jank](../backlog/stats-present-interval-jank.md) | pacing | verify | Windows, Mac, tablet | M | stage 2 plus timestamp validation |
| [stats-window-frames-zero](../backlog/stats-window-frames-zero.md) | pacing | investigate | tablet | S | not reproduced |
| [deep-links](../backlog/deep-links.md) | platform | ready | Mac | M | macOS .app bundle and the player's scheme remain |
| [haptic-waveforms](../backlog/haptic-waveforms.md) | platform | decide | Pixel | M |  |
| [haptics-at-present](../backlog/haptics-at-present.md) | platform | investigate | Pixel | M | measure call-to-actuator latency first |
| [location-module](../backlog/location-module.md) | platform | ready | Pixel, Mac, Windows | M |  |
| [physical-display-density](../backlog/physical-display-density.md) | platform | verify | TV | S |  |
| [reduce-motion-preference](../backlog/reduce-motion-preference.md) | platform | ready | Mac, Windows | S |  |
| [webview](../backlog/webview.md) | platform | decide | - | L | scope depends on the use case |
| [android-auto-parked-games](../backlog/android-auto-parked-games.md) | release | decide | DHU, Pixel | L |  |
| [android-per-app-libraries](../backlog/android-per-app-libraries.md) | release | decide | - | L |  |
| [android-r8-library-shrink](../backlog/android-r8-library-shrink.md) | release | ready | tablet | M | smoke-run a packed APK |
| [android-tv-play-distribution](../backlog/android-tv-play-distribution.md) | release | decide | TV | M |  |
| [app-icons](../backlog/app-icons.md) | release | ready | Mac, Windows, TV, look | L | stage 3: packed executables |
| [icon-svg-rasterization](../backlog/icon-svg-rasterization.md) | release | ready | - | S |  |
| [make-goals-and-dist-profile](../backlog/make-goals-and-dist-profile.md) | release | verify | Mac, Android | S | darwin and Android publish builds |
| [packed-exe-signable-container](../backlog/packed-exe-signable-container.md) | release | ready | Mac, Windows | L | signing certificates |
| [play-store-aab](../backlog/play-store-aab.md) | release | ready | Play Console | L | upload needs your account |
| [release-example-parity-check](../backlog/release-example-parity-check.md) | release | ready | - | S |  |
| [release-readiness-checks](../backlog/release-readiness-checks.md) | release | ready | - | M |  |
| [website-build-in-ci](../backlog/website-build-in-ci.md) | release | ready | - | S |  |
| [anvil-texture-and-mask-blur-reads](../backlog/anvil-texture-and-mask-blur-reads.md) | renderer | verify | TV, Windows, Pixel, look | M | desktop reference diff first |
| [context-recovery-3d-scene-black](../backlog/context-recovery-3d-scene-black.md) | renderer | investigate | tablet | M |  |
| [desktop-msaa-8x](../backlog/desktop-msaa-8x.md) | renderer | parked | - | S | parked 2026-08-27; one constant if wanted |
| [gpu-compressed-mutable-textures](../backlog/gpu-compressed-mutable-textures.md) | renderer | ready | Pixel | M |  |
| [gpu-depth-func](../backlog/gpu-depth-func.md) | renderer | ready | - | S |  |
| [gpu-driver-faults](../backlog/gpu-driver-faults.md) | renderer | ready | all devices | L | the device checks for a wrong picture |
| [gpu-pipeline-blend-modes](../backlog/gpu-pipeline-blend-modes.md) | renderer | parked | - | S | demand-driven |
| [gpu-stream-buffers](../backlog/gpu-stream-buffers.md) | renderer | parked | - | M | lost to the lease; needs a justification |
| [gpu-target-damage](../backlog/gpu-target-damage.md) | renderer | parked | - | M | build none until a consumer exists |
| [gradient-color-transition](../backlog/gradient-color-transition.md) | renderer | ready | - | S |  |
| [live-texture-content-damage](../backlog/live-texture-content-damage.md) | renderer | ready | TV | M |  |
| [macos-renderer-read](../backlog/macos-renderer-read.md) | renderer | verify | Mac, look | S |  |
| [shader-input-content-change-rebuilds](../backlog/shader-input-content-change-rebuilds.md) | renderer | parked | - | M | revisit when it shows in paintMs |
| [snapshot-outside-window-empty](../backlog/snapshot-outside-window-empty.md) | renderer | investigate | - | S | repro and a test first |
| [spatial-cull-pass-per-sink-cost](../backlog/spatial-cull-pass-per-sink-cost.md) | renderer | ready | tablet | M | profile on the tablet |
| [texture-tile-mode](../backlog/texture-tile-mode.md) | renderer | ready | - | S |  |
| [texture-upload-leases](../backlog/texture-upload-leases.md) | renderer | parked | TV | M | its urgent consumer left |
| [router-link-parent-stack](../backlog/router-link-parent-stack.md) | router | ready | - | S |  |
| [router-per-entry-retention](../backlog/router-per-entry-retention.md) | router | ready | - | M |  |
| [module-feature-flags](../backlog/module-feature-flags.md) | runtime | ready | - | L | decided 2026-10-12; staged |
| [runtime-optimization](../backlog/runtime-optimization.md) | runtime | ready | - | M | starts with a size audit |
| [parse-svg-clip-path](../backlog/parse-svg-clip-path.md) | svg | ready | tablet | M | measure clip cost on Android |
| [parse-svg-tree](../backlog/parse-svg-tree.md) | svg | ready | - | M |  |
| [color-glyph-cells](../backlog/color-glyph-cells.md) | text | ready | look | M |  |
| [font-styles-share-one-atlas](../backlog/font-styles-share-one-atlas.md) | text | decide | - | M | planned; one question with a recommendation |
| [rich-text-editor](../backlog/rich-text-editor.md) | text | ready | - | M | inline atoms, list markers |
| [text-bidi](../backlog/text-bidi.md) | text | ready | - | L |  |
| [text-decoration-rest](../backlog/text-decoration-rest.md) | text | decide | - | M | planned; two questions with recommendations |
| [text-label-centering](../backlog/text-label-centering.md) | text | ready | look | M | simulate before building |
| [text-line-breaking-quality](../backlog/text-line-breaking-quality.md) | text | ready | - | L |  |
| [text-multi-child-replacement](../backlog/text-multi-child-replacement.md) | text | investigate | - | S | repro first |
| [text-selection-touch-word](../backlog/text-selection-touch-word.md) | text | ready | tablet | M | feel on touch |
| [text-zoom-distance-field](../backlog/text-zoom-distance-field.md) | text | decide | TV, Pixel, look | L | a design question |
| [vr-openxr](../backlog/vr-openxr.md) | xr | decide | headset | L | three decisions before stage 1 |
