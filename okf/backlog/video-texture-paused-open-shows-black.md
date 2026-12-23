---
title: A video texture opened paused shows black until the first seek or play
description: A texture player that was opened and never played holds an all-zero texture, although the clip's frame 0 is not black; a paused HTML video shows its first frame once it has data, so decode and latch frame 0 at open.
created: 2026-12-23
---

# A video texture opened paused shows black until the first seek or play

## Symptom

On the tablet on 2026-12-23, read back with `/texture`: a player that was
just opened and is still paused holds a black, all-zero texture. The first
seek or the first `play` brings the picture. The clip's frame 0 is not
black. It was the same on the build before the platform codecs moved to
ore and on the build after, so it is not from that move. It was not read
on the desktop.

## Prior art

A paused HTML `<video>` shows its first frame as soon as it has the data
for it (`readyState` at `HAVE_CURRENT_DATA`); the poster attribute exists
for the time before that. An app that opens a clip paused, as a still,
expects the same.

## Done looks like

- A texture player opened paused holds frame 0 once it is ready, on
  every platform: `ready` means the texture has a picture.
- A test opens a clip paused, waits for `ready` and reads the texture
  back: it is frame 0, not zeros.
- The plane route is read too, and behaves the same or its difference is
  stated in `gui/video.d.ts`.

## First step

Read the desktop: open paused, wait for `ready`, read `/texture`. If the
desktop holds frame 0, the gap is in the Android path's first output; if
it is black too, the latch waits for a due frame that a paused player
never has, and the open needs one take of its own.
