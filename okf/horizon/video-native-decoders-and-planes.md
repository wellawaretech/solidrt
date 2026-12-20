---
title: Native video decoders and real video planes off Android
description: Video decodes with libvpx in software everywhere except Android, and only Android composites a video as a native plane; each platform's hardware decoder (VA-API, V4L2, VideoToolbox, Media Foundation) and its native plane (a sample-buffer layer, a composition surface, a Wayland subsurface) is a project of its own, an optimization over a path that works, so whether and where to do them is open.
created: 2026-12-19
---

# Native video decoders and real video planes off Android

Split from [video-playback](../backlog/video-playback.md) on 2026-12-19, when
the parked items were reviewed. The transport work stays in that item; this is
the part whose question is whether we want it, and where first.

Android already has both halves: fullscreen video on the TV and the tablet
decodes in hardware and is composited as a native plane. This item is the
same thing for every other platform.

## What exists

- One decode pipeline on every platform: VP9 and Opus in WebM, decoded with
  vendored libvpx in software off Android, and with AMediaCodec on Android
  (buffer mode for a texture, surface mode for the plane). It plays in sync,
  with seek.
- Fullscreen video on Android goes through the native plane
  ([android-video-punch-through](../done/android-video-punch-through.md)): the
  decoder's output is composited by the system under the UI. Off Android,
  `present: "plane"` answers a "no-plane" error that the app can key on, and
  the video goes through a texture.

## The two halves

1. **Hardware decoders**, one rung per platform behind the existing decoder
   trait (the list postponed in video-playback on 2026-08-12):
   - desktop Linux: VA-API, a stateless API, through the `cros-codecs` crate
     (ChromeOS's decoder layer over cros-libva) rather than our own bitstream
     parsing;
   - Raspberry Pi 4: V4L2 stateful memory-to-memory;
   - macOS and iOS: VideoToolbox;
   - Windows: Media Foundation.
2. **Real planes**, so a video is composited by the system without passing
   through a texture: a sample-buffer display layer on macOS and iOS, a
   composition surface on Windows, a subsurface on Wayland. Each is a
   window-system integration of its own, in ore.

## The case for

- CPU and power: a 1080p software decode is what keeps a weak device from
  playing fluently, and a laptop or phone pays for it in battery.
- The plane removes the texture upload (about 3 MB a frame at 1080p) and lets
  the system composite.
- Prior art: browsers and the platform players (Chrome, the platforms' own
  video views) use hardware decode and native planes where the platform offers
  them. Recalled, not checked in this split.

## The case against

- Since VP9 replaced H.264 (2026-09-12) these are optimizations, not
  prerequisites: the software path works and has no patent question.
- Each rung is a per-platform project with its own driver matrix, and each
  needs a device to prove it.

## What would make it worth doing

A measured case where the software path is not good enough on a target we
ship to: a device that cannot play a 1080p clip in sync, or a battery cost an
app reports. The first rung would be the platform of that case.
