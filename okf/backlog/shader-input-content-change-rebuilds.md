---
title: A shader element whose input texture changes every frame rebuilds its recordings
description: A <shader> over a live texture (camera, video, a per-frame target) re-records itself and every recording above it on each content change, so the advertised video and camera filter path costs a re-record per frame; a content change that keeps the input's handle takes the <texture> path instead: area damage, no re-record.
created: 2026-11-19
---

# A shader element whose input texture changes every frame rebuilds its recordings

## Decided (2026-12-19)

The section below holds the outcome of the 2026-12-19 review of the parked items, as the maintainer accepted it. Where it and the older text disagree, it wins. This is an engine: the item is decided on its merits, not on demand (GUARDRAILS.md section 1).

Not rare: the camera notes content on the UI thread every frame
(alloy/src/camera/mod.rs) and so does the video latch's UI-side peek
(alloy/src/context/texture.rs), and the video design advertises a `<shader>`
over the video texture as its first post-processing tier. In anvil a
`DrawTexture` and a `DrawShader` input hold the same `Texture` handle type, so
the reason for the difference does not hold.

Scope: way out 1. A content change that keeps the input's handle gives a
`<shader>` the treatment a `<texture>` gets: the node's area damaged, no
re-record, the revision unchanged. A re-creation at the same id (the camera
re-creates its texture on a size change) still re-records; trace how the two
are told apart when planning. Plan it beside video-playback's plane ids for
app shaders: both are about app shaders over live video.

Done looks like: a lib test in alloy/src/tests that a content change of a
shader input leaves the recordings above it in place and damages the node's
extent; on the TV, a `<shader>` over a 720p video inside a recording boundary
shows `paintMs` and `nodesPainted` flat against the same scene with a
`<texture>`.


## What happens

`RenderTree::texture_content_changed` (alloy/src/rendertree/tree/mod.rs)
damages a `<shader>` node whose input id is in the changed set with
`Damage::Paint` on the whole node: the node re-records, and so does every
recording above it, and the revision moves. A `<texture>` showing a live
id takes the cheaper present-only route, because its draw is one texture
quad the raster thread can re-present from the retained recording.

A `<shader>` cannot take that route as it stands: its inputs ride in the
recorded op (`Op::DrawShader { inputs }`, the texture handles resolved at
record time), so the recording is the thing that names the texture.

## When it matters

Only with an input that changes every frame: a video or camera texture,
or a shader target rendered per frame bound as an input. The stage 3
measurement sampled static inputs. The cost is the node's own record
walk plus the recordings above it per frame, visible in `paintMs`.

## Ways out

- Let the content-change path mark the node present-only when the
  recording's op already references the id (the handle is the same; only
  the texels moved), as `<texture>` does. Needs the walk to tell "this
  recording's draw_shader binds id N" without re-recording.
- Or bind inputs by id at execution instead of by handle at record time,
  which is the key-versus-placement question the text stage decided
  against for glyphs; not worth reopening for this alone.
