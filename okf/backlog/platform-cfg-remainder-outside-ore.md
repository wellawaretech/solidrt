---
title: The platform cfg sites still outside ore - alloy's and lattice's, after the wave that takes forge's and flux's
description: 135 lines outside ore choose by platform (cfg target_os, windows, unix, cfg_attr and cfg! forms), in forge and lattice 51 each, alloy 17 and flux 16; the wave in flight takes forge's and flux's and names forge's exceptions, and alloy's 17 and lattice's 51 have no item, though CLAUDE.md says existing OS code moves to ore now.
created: 2026-12-23
---

# The platform cfg sites still outside ore - alloy's and lattice's, after the wave that takes forge's and flux's

From the ore review of 2026-12-10 in [okf/review/](../review/ore.md):
"Layering and style" (100 sites by its count) and recommendation 12
("finish or ring-fence the remainder; list the allowed exceptions"). Filed
by the triage of 2026-12-23. The rule: CLAUDE.md, "Projects" ("their
existing OS code moves to ore now, not when a feature touches it").

## The count

`bun scripts/audit.ts --all` counts the remainder. Until 2026-12-23 it
matched `cfg(target_os ...)` only and read 101; `cfg(windows)`,
`cfg(unix)`, `cfg!(..)`, `cfg_attr(..)`, `target_family` and a predicate
that spans lines passed it, and four `cfg(windows)` sites entered
`forge/src/intl/zone.rs` after the rule unreported. The check now covers
those forms and reads 135 on main:

| Crate | Lines | Largest files |
|---|---|---|
| lattice | 51 | `lib.rs` 20, `entry.rs` 11, `go/connection.rs` 7, `wake.rs` 5, `gl_libs.rs` 4 |
| forge | 51 | `video/texture.rs` 13, `video/mod.rs` 8, `subprocess.rs` 6, `video/encode.rs` 6, `intl/zone.rs` 4, `process.rs` 4 |
| alloy | 17 | `egl_headless.rs` 8, `frame_timestamps.rs` 8, `app.rs` 1 |
| flux | 16 | `alloy_plugins/video.rs` 16 |

## What is already taken

- okf/plans/mediacodec-into-ore.md: forge's `video/` sites and flux's
  video plugin (48 of the lines).
- okf/plans/subprocess-process-group.md: forge's `subprocess.rs`,
  `process.rs`, `process/crash.rs` and the time zone lookup in
  `intl/zone.rs` (16).
- The same wave (okf/plans/wave-sprites-and-frame-time.md) accepts five
  conditionals in forge as named exceptions under an "Exceptions" heading
  in okf/design/platform-layering.md: the GSO workaround in
  `p2p/endpoint.rs`, socket2's gate in `net.rs`, the path syntax in
  `path.rs`, the ABI check in `video/vpx/ffi.rs`, and the build facts
  `cfg(vpx)` and `cfg(wasm_native)`. Its platform lane makes them the
  audit's allow list.

After that wave forge and flux are done. What follows is what it leaves.

## What has no item

- **alloy**: the headless EGL holder (`egl_headless.rs`) and the frame
  timestamps (`frame_timestamps.rs`). Both reach the OS, so by the
  placement questions they are ore's.
- **lattice**: 51 lines (`lib.rs`, `entry.rs`, `go/connection.rs`,
  `wake.rs`, `gl_libs.rs`, and single lines in five more files). Some are
  host concerns lattice may keep by its own rule ("it reaches ore for host
  concerns only": the Android entry, the init order); each line is either
  that and named in the exceptions list, or it moves.

## Done looks like

- Every line the audit counts is in ore, or is named in the exceptions
  list of okf/design/platform-layering.md with its reason.
- The audit fails on a counted line that is not in that list, so the
  remainder is zero by construction and `--all` stops reporting a count.
- alloy holds no `cfg(target_os)`.
- Built on Android and on a second desktop OS before the review.
