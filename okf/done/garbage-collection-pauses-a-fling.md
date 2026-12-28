---
title: A garbage collection stops the JS thread for 60 to 80 ms, and can cost a fling
description: QuickJS collects its cycles in one pass on the JS thread, when the heap has grown by half; on an Android tablet that is one gap of 80 to 99 ms in every few swipes of a list. The runtime collects when the app is at rest, with a bound on the growth for an app that never rests; the app can choose, ask for a collection and see each one; and a lift reads the raw positions of the finger, so that a late frame does not end a fling.
created: 2026-12-28
completed: 2026-12-28
---

# A garbage collection stops the JS thread for 60 to 80 ms, and can cost a fling

Found on 2026-12-28 on the SM-T500 with
[frame-thread-on-fast-cores](frame-thread-on-fast-cores.md). It is about
every app, not about lists. The plan was approved, built and
measured on the same day; the maintainer flung the list on the tablet and
approved the result.

The hardest requirement: no motion pays for a collection, and the heap of an app
that never rests stays bounded, without a change to the engine. A prototype of
the mechanism below did both parts that a device can show.

## What was read

On the tablet: release player with the frame threads on the fast cores, a dev
bundle of a `VirtualList` with 10,000 messages, synthetic swipes. The engine was
patched to log each collection.

### The gap is the collection

Three swipes for each recording, six recordings for each row, interleaved.

| Collection | Gaps from a collection in motion | Frames per second |
|---|---|---|
| as it is | one in each of the 6, 80 to 99 ms, of which the collection is 45 to 57 | 57 to 59 |
| off | none | 58 to 60 |

Of the gaps over 40 ms, three of 41 to 44 ms (as it is) and one of 47 ms (off) had
no collection in them.

### What a collection costs

| Heap | Objects | Of them garbage | Time |
|---|---|---|---|
| 9.4 MB | 29,000 | 0 | 12 to 23 ms |
| 14.8 MB | 65,000 | 36,000 | 51 to 62 ms |
| 21 MB | 115,000 | 0 | 79 ms |
| 59 MB | 359,000 | 330,000 | 246 ms |

- The time follows the number of objects, not the bytes: about 0.4 to 0.8 us for
  a live one, and about 0.7 us for a dead one, freeing included.
- A start collects many times for nothing. An app with a heap of 21 MB had nine
  collections in its first two seconds, 168 ms together, and they freed 5 KB.

### What makes the garbage

- Mounting and unmounting. One fling of the list leaves about 11,000 objects in
  cycles, 1.7 MB. Reference counting never frees them.
- A frame loop makes none. Twelve animated examples (2d, 3d, one list) ran 20 s
  longer without a collection, headless on the desktop. Nine had the same heap
  to within 1 KB, `tiles` and `streaming` grew by about 0.5 MB, the list by 8 MB.
- So an app that never rests grows only while it also mounts and unmounts.
- Nine other heaps on the desktop (the player, the console, three demo apps, four
  examples) are 2 to 12 MB, 7,000 to 47,000 objects.

### The lost fling is the gap, not the collection

One swipe of 110 ms with no collection, the JS thread stopped for 80 ms at a set
time after the down:

| Stop begins at | Longest time without a position | Travel |
|---|---|---|
| no stop (2 swipes) | 24 ms | 2,310 px |
| 20 and 50 ms (4 swipes) | 64 to 102 ms | 386 to 434 px |
| 80 and 100 ms (4 swipes) | 32 ms or less | 2,290 to 2,360 px |

The raw positions are not lost. The pump keeps feeding the resampler, with their
own times. A frame then dispatches only the newest, the tracker reads the hole as
a stop (`VELOCITY_STOP_GAP_MS`), one sample is left in the fit, and the velocity
is zero.

### The prototype

A collection at rest (no frame demanded, no finger down, for 200 ms, and 2 MB of
growth), a threshold of 32 MB of growth, and every raw position delivered:

- Four recordings of three swipes: no gap of more than 40 ms. One collection
  after each, of 51 to 55 ms, with nothing in motion.
- The same stop at 20, 40, 50 and 60 ms: 2,334 to 2,358 px, as without it.

## Public API

```ts
// @solidrt/core: a runtime policy, a member of runtimePolicies
interface GarbageCollectionState {
  /** Collect when the app is at rest and the heap has grown. */
  atRest: boolean
  /** Bytes the heap may grow after a collection before the runtime collects
   * in the middle of work. Infinity: never. */
  headroom: number
  source: PolicySource
}
garbageCollection(): GarbageCollectionState
setGarbageCollection(options: { atRest?: boolean; headroom?: number } | null): void

// flux:process: every host, isolates included
collectGarbage(): GarbageCollectionRecord
memoryUsage(): { rss: number; heapUsed: number; collections: GarbageCollectionStats }

interface GarbageCollectionRecord {
  cause: "rest" | "headroom" | "app" | "engine"
  /** null for "engine": the engine does not say when it began. */
  ms: number | null
  freedBytes: number | null
}
interface GarbageCollectionStats {
  count: number
  totalMs: number
  maxMs: number
  last: GarbageCollectionRecord | null
}

// PointerEvent
getCoalescedEvents(): PointerEvent[]
```

- The default is `{ atRest: true, headroom: 32 MB }`.
- An app that wants full control sets `{ atRest: false, headroom: Infinity }` and
  calls `collectGarbage()` at its level change.
- The dev stats get `jsHeapBytes`, `gcCount`, `gcLastMs` and `gcMaxMs`, so
  `get_stats` and the overlay show a collection.

## Mechanism

1. **flux: the heap size.** A counting allocator over `RustAllocator`, passed to
   `AsyncRuntime::new_with_alloc`. It is an addition for each allocation.
   `JS_ComputeMemoryUsage` is no option for this: it walks the heap.
2. **flux: one collector** (`heap.rs`), which owns the size after the last
   collection, the options and the record. Each collection that we start goes
   through it and is timed.
3. **lattice: at rest.** The frame closure asks after its work. Idle ticks bring it
   there also when nothing is painted, so there is no timer. Rest is: no frame
   produced or demanded, no pointer moved, no button or finger down, for `REST`
   (200 ms), and the heap grew by `REST_GROWTH` (2 MB). A new engine starts as
   busy. A stepped run (tests, render) and a paused dev clock never collect at
   rest, so their frames stay the same.
4. **lattice: the bound.** The same place collects when the growth passes the
   headroom. So the pause falls between two frames, and it is timed.
5. **The engine's threshold is the last resort**, at two headrooms, for one long
   turn of JS and for an app that runs without frames in the background. A
   threshold that changed tells us that the engine collected. It never goes above
   an engine's `memory_limit`.
6. **An engine without frames** (an isolate, a windowless host, the `flux` binary)
   keeps the engine's own rule. A pause there stops no frame. `collectGarbage` and
   `memoryUsage` work there too.
7. **The raw positions.** The resampler keeps what each dispatch covered, at most
   its 100 ms of history. The router maps them into the frames of each target at
   the dispatch, as the event itself is. `getCoalescedEvents()` makes the event
   objects when it is called, once per target, so a move that nobody asks about
   makes none. An event holds no reference to itself: each one would be a cycle,
   garbage for the next collection.
8. **core: the trackers.** `createPan`, `createTransform`, `createSwipe` and the
   pointer feed push the coalesced positions through one helper. A predicted move
   has none. The gap rule stays: a hole in the raw positions is a finger that
   stopped.

## Decisions

| Chosen | Rejected, and why |
|---|---|
| Collect at rest | In the time left in a frame, as V8 does: ours cannot be split, and on the tablet it is longer than a frame |
| A plain bound for an app that never rests | A guess of the next collection's time, to fit it into a frame on a fast machine: an animation makes no garbage, so the case is rare |
| Two values, `atRest` and `headroom` | Named modes as in Unity: each mode is one pair of the two |
| Our allocator counts | A patch of the engine, or a walk of the heap |
| The raw positions, under the web's name | A longer `VELOCITY_STOP_GAP_MS`: a finger that rests would fling. Or a flag "the thread was late" on the event: the fit still has one position |
| Isolates keep the engine's rule | One rule for all: they have no rest to see |

Prior art: V8 with Chrome's scheduler and Flutter's engine (`Dart_NotifyIdle`)
collect in idle time; Unity has `GarbageCollector.GCMode` and `GC.Collect` for
the app. Android's velocity tracker takes the raw samples of a batch, and the web
has `getCoalescedEvents`.

## Steps

1. flux: the allocator, the collector, `flux:process`, with the types.
2. lattice: rest, the bound, the policy with its setter, the stats.
3. core: the reader and the setter in `runtimePolicies`.
4. alloy, flux, core: the coalesced positions, and the four trackers.
5. Docs: `agents/runtime-policies.md`, `agents/performance.md`, the performance
   guide, the pointer event reference, `flux:process`, `debugging.md`,
   `okf/design/frame-timing.md`, `okf/notes/pointer-coalescing-traps.md`, and the
   threshold line of [app-runtime-config](../backlog/app-runtime-config.md).

One implementer, one item. No new dependency.

## Tests

| Where | What |
|---|---|
| flux | The count follows allocations and a collection; a cycle is freed by `collectGarbage`; the record and its cause; a collection of the engine is seen; the threshold stays below a memory limit |
| lattice | Rest needs all its conditions; a pointer that is down holds it; the bound collects; a stepped run never collects at rest; the policy's layers |
| alloy | The positions that a dispatch covered, over a block, with an up right after it, and for a predicted move |
| core | A swipe with an 80 ms hole in its moves flings as without it; a finger that rests before the lift does not; the policy's reader, setter and TypeError |

## Measurements, after the review

| Device | Reading | Time |
|---|---|---|
| Tablet | The recordings above, before and after; a stop at 20 to 100 ms; the time of a drag's JS with the coalesced positions | 15 min |
| Tablet | An animation that never ends beside flings: the heap stays below the bound; the pause at 32 MB | 5 min |
| Tablet | The maintainer flings the list for 40 s | 2 min |
| Desktop | The allocator: JS benchmarks before and after | none |

## Readings of the finished build

An SM-T500 tablet, release, the list of 10,000 messages, 2026-12-28. "Before" is
the build without this change.

| Reading | Before | After |
|---|---|---|
| 18 flings in series of three: collections in motion | 6, each a gap of 80 to 99 ms | 0; the heap is collected between the series |
| Flings that kept their distance | 18 of 18 | 18 of 18 |
| JS stopped for 20 to 100 ms, 20 or 50 ms after the finger is down | see "The lost fling" above | 12 of 12 flings of 2305 to 2386 px; without a stop 2358 and 2371 px |
| Most positions in one move after such a stop | 1 | 12 |
| An endless animation and 48 flings | not read | 2 collections, 177 and 183 ms, at 44 to 46 MB |
| One frame every 100 ms, with garbage | not read | none while it ran, one at rest after it, 29 ms |
| JS of a frame in a slow drag, median of 12 | 1.3 ms | 1.4 ms, inside the spread of one build (1.2 to 1.6 ms) |

Gaps of 41 to 58 ms in motion are left in both builds. No collection is in them.

## Open points

None. By the maintainer, 2026-12-28:

- The default headroom is 32 MB, and the app can set it. That is about 19 flings
  of the list without 200 ms of rest between them, and then one pause: 177 and
  183 ms in the finished build. With 16 MB it is about 100 ms after 10 flings,
  which is interpolated from the readings above, not read.
- `collectGarbage` and the counts are in `flux:process`, where `memoryUsage` is,
  because isolates need them too. The policy is in core, with the others.
- Fable reviews the code.

## Done looks like

- The recordings above have no gap from a collection in a swipe or its fling.
- A swipe under a JS thread that is stopped for 80 ms flings as without the stop,
  with a test.
- An app that never rests keeps a bounded heap.
- The app can see the collections, ask for one, and choose the policy.
