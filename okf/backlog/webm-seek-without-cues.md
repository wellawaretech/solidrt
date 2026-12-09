---
title: Seek a WebM stream that has no Cues
description: A WebM without Cues reports seekable() true, then its first seek fails with "stream has no cues, cannot seek" and playback stops; the fix seeks without an index (a learned index, a byte-position search, the first Cluster as the floor) so seekable() is true and honest.
created: 2026-12-09
---

# Seek a WebM stream that has no Cues

## Symptom

`createVideo` on an http(s) WebM (VP9 + Opus) whose file has no Cues
element. Once open, `seekable()` is `true` and `duration()` is known. A
`seek(0)` then sets `error()` to "stream has no cues, cannot seek" and
playback stops (`playing()` false). The call throws nothing, and the app
log shows nothing. The only way back to 0 is a new `createVideo`.

Streams without Cues are common: a recorder that writes as it goes
(MediaRecorder, a muxer on a pipe) has no index to write.

## Cause

- `MediaInfo::seekable` is `facts.seekable` (forge/src/video/webm.rs, the
  `open_tracks` constructor). That says the byte source can seek. It says
  nothing about whether the demuxer can find a time in it.
- `WebmDemuxer::seek` refuses when it has no cues: none in the header, and
  none at the SeekHead's tail pointer (or that pointer failed to load,
  which only warns).
- By then the worker has committed to the seek (forge/src/video/worker.rs,
  `seek`): the presenter is flushed, the reader's queues are empty and a
  new epoch has begun. The reader publishes the refusal as the epoch's
  error, and the worker fails the stream.
- Both the reader (`[forge::video] seek: ...`) and the worker's `fail`
  call `log::warn!`, but the reporter saw nothing in the app log. Where
  those warnings go is part of this item.

## Done

- On a seekable source, `seek(t)` lands on the keyframe at or before `t`
  and resumes at `t`, with or without Cues. `seekable()` stays
  `facts.seekable` and is now true to its doc ("whether `seek` does
  anything").
- The cost without Cues is bounded: a seek back into what already played
  costs what a seek with Cues costs, and a seek ahead costs a logarithmic
  number of small reads, not a read and decode of everything before the
  target.
- A seek failure reaches the app log.

## Approach

Seeking without an index is solved prior art. ffmpeg's matroska demuxer
parses clusters forward from the last known index entry and adds entries as
it goes. GStreamer's matroskademux searches byte positions when the file
has no index. The demuxer gets three layers, tried in order:

1. **Learned index.** Every cluster the walk enters, and every keyframe in
   it, adds a cue point (keyframe pts, cluster offset) to `cues`. This
   costs nothing during playback. A loop, or a seek back into what already
   played, is then as exact and as cheap as with real Cues. It also helps
   a file whose Cues are sparse.
2. **Byte-position search** for a target past the learned index, when the
   end is known (the Segment's size, else the source's length).
   Interpolate a byte offset between the bracketing known points. Then
   scan forward from there for a Cluster id and validate it: a plausible
   size, a Timestamp as its first child, a block after that. Read its
   timestamp and narrow the bracket. Every cluster found joins the index.
   When the bracket is within `STREAM_SKIP_BY_READ_BYTES` (forge/src/source.rs),
   stop probing and read through: on an http source a forward skip that
   short costs less than another request.
3. **Keyframe.** Clusters can open mid-GOP (the gop fixture does). From
   the lower bracket, read up to the target and keep the last keyframe at
   or before it. If there is none, step the bracket back one cluster and
   repeat. The GOP length bounds this.

The floor, for a target before the second known cluster, or a stream with
no known end (an unknown-size Segment on a source with no length): seek to
the first Cluster, whose offset open records, and walk forward. The
demuxer's resume rule (`resume_us` is the later of the target and the
epoch's first keyframe) and the worker's skip already make that a correct
seek. It is only slow for a far target. Unknown-size clusters (a live
writer) cannot be skipped by size, so on such a stream the floor is the
only layer. That stream is rarely seekable anyway.

`load_cues` failing becomes the same case as no Cues: the layers take
over instead of the seek erroring.

Staging: the floor alone fixes the reported symptom (a seek to 0) and is
small. It can land first, with layers 1 to 3 behind it.

## Tests

In forge/src/tests/webm.rs, on the gop fixture with its Cues and the
SeekHead's Cues entry removed:

- A seek to 0 replays from the start.
- A seek to the middle, and one near the end, resume at the target from
  the keyframe before it (the same assertions as
  `a_seek_resumes_at_the_target_from_the_keyframe_before_it`).
- After playing through, a seek back reads no bytes before the target's
  cluster (the learned index).
- The same file with unknown sizes (`with_unknown_sizes`) still seeks,
  through the floor.

In forge/src/tests/reader.rs, over http: a far seek on a stream without
Cues makes a bounded number of requests.

## Not in scope

A failed seek that leaves playback where it was. The worker flushes before
the reader's seek lands, so keeping playback would mean deferring the flush
until the reader confirms. With this item, a seek on a seekable source no
longer fails for lack of an index. The failures left (an I/O error, a cue
that does not point at a cluster) are stream failures, and failing the
stream on them is correct.
