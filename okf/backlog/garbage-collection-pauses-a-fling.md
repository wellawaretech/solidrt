---
title: A garbage collection stops the JS thread for 60 to 80 ms, and can cost a fling
description: QuickJS collects its cycles in one pass on the JS thread, when the heap has grown by half; on an Android tablet that is one gap of 66 to 84 ms in every few swipes of a list, and when it falls under the finger the fling is lost. Find when the runtime may collect, so that no motion pays for it, and make a late frame not end a fling.
created: 2026-12-28
---

# A garbage collection stops the JS thread for 60 to 80 ms, and can cost a fling

Found on 2026-12-28 on the SM-T500 with
[frame-thread-on-fast-cores](../done/frame-thread-on-fast-cores.md), with the
frame threads pinned to the fast cores. It is about every app, not about lists.

## What was read

Release player, a `VirtualList` of messages, three swipes for each recording.

- Each of the 12 pinned recordings has exactly one gap of more than 60 ms (66 to
  84), all in the third swipe or its fling. The rest runs at 56 to 59 frames per
  second.
- `sol-ui` runs for 60 to 78 ms of the gap and waits for 0 to 1. A CPU profile of
  one gap has `mark_children`, `JS_RunGC`, `js_free_rt`,
  `js_bytecode_function_mark` and `gc_decref_child` on top.
- In five of the 12 the gap fell 114 to 143 ms after the swipe began. In those
  five, and only those, the list did not fling (about 500 px of travel, not
  2,400). Without the pin it was two of 12.

- Flung with a finger for 39 s of motion, the same list has ten single gaps of 66
  to 84 ms, one in about every 4 s, and the maintainer sees them: "sometimes a big
  stutter, most of the time flawless". They are what is left of the stutter.

## What is known

- QuickJS frees by reference count; the collection is only for cycles. It runs
  inside an allocation, when the heap passes a threshold, over the whole heap,
  and cannot be split. The threshold starts at 256 KiB and is set to 1.5 times
  the heap after each collection (`js_trigger_gc`, `quickjs.c`).
- We set nothing: `Runtime::set_gc_threshold` and `Runtime::run_gc` of rquickjs
  are not used outside tests. [app-runtime-config](app-runtime-config.md) lists
  the threshold as a later config key.
- The lost fling, likely and not proven: no position arrives while the thread is
  stopped, and the velocity tracker takes a gap of more than 40 ms as a stop
  (`VELOCITY_STOP_GAP_MS`, `packages/core/src/velocity.ts`), so it fits only what
  came after. Any late frame of that length can do it, not only a collection.

## Open points

1. **When to collect.** Proposal: at rest (no frame demanded, no pointer down),
   when the heap has grown enough, with the threshold as the bound for an app
   that never rests. Read first: the heap of a real app, how much a collection
   frees, and its time by heap size.
2. **The bound.** An app that animates for minutes must still collect. How far may
   the heap grow on a device with little memory?
3. **The knob and the observable.** The app must be able to see a collection (a
   counter and its time in the stats) and to ask for one at a good moment, such as
   a level change. Read what other engines offer.
4. **Isolates** have a heap of their own and no frames. Say what holds there.
5. **The velocity after a late frame.** The platform has the positions of the
   finger with their times, also those that arrived in the block. Find where they
   are lost, and give the tracker what it needs to tell a stopped finger from a
   stopped thread.

## Done looks like

- The recordings above have no gap from a collection in a swipe or its fling.
- A swipe under a JS thread that is stopped for 80 ms flings as without the stop,
  with a test.
- An app that never rests keeps a bounded heap.
- The app can see the collections.
