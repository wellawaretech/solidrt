---
title: A virtualized list for long scrolling content
description: A long list mounts a node tree for every row, because the only shape is a For in a ScrollView; paint skips the rows off screen, but creating, laying out and keeping them does not. First a probe of what 1k and 10k rows cost, then a list component over a headless window in core that mounts the rows near the viewport, with rows of unknown height and a scroll offset the runtime animates.
created: 2026-12-27
---

# A virtualized list for long scrolling content

## Problem

An app that shows a long list (messages, a log, search results, a file
tree) has one shape for it: a `<For>` inside a `<ScrollView>`. That mounts
every row, on screen or not.

Paint is not the problem.
[paint-viewport-culling](../done/paint-viewport-culling.md) skips the
subtrees outside the viewport. What still grows with the length of the list:

- the mount: the component run, the signals and one FFI write per prop, for
  each row, before the first frame of the screen;
- a full layout when something changes the width of every row;
- the memory of the nodes, the shaped text and the reactive graph.

None of the three is measured for a list. The gap itself is known: priority
5 in [the August project review](../notes/project-review-2026-08.md), and
"No virtualized list" in `docs/guides/coming-from-react-native.md`.

## First step: a probe

Mount a plain `<For>` of 100, 1,000 and 10,000 rows (an avatar shape and two
texts) in a `ScrollView`, on a release client on the desktop, the tablet and
the TV. Read the time to the first frame, the time of a relayout after a
width change, the memory, and the frames during a fling. The result says from
how many rows an app needs the list, and that number goes in the docs. It
also gives the figures that the component is compared with.

## Done looks like

- A list component in `@solidrt/components` takes the data and a row
  function, and mounts only the rows near the viewport. The mount time and
  the node count do not grow with the length of the data.
- Rows can have different heights that the app does not know in advance. An
  app that does know them says so, and then no row is measured.
- The row under the reader's eye does not move when a row above it is
  measured, inserted or removed.
- No blank area during a wheel burst, a drag or a fling, on the desktop and
  on the tablet. What a very fast fling shows is a documented limit with a
  knob (how far beyond the viewport rows are mounted).
- `scrollTo` an index works for a row that was never mounted.
- An app can read which rows are mounted and which are visible. "Load more
  near the end" is written against that.
- Vertical and horizontal, as `ScrollView`.
- Focus navigation (a TV remote, Tab) walks past the edge of the mounted
  rows. The focused row stays mounted when it scrolls away.
- The React Native guide and the components AGENTS file describe it, and an
  example shows it with a data set of 10,000 rows.
- Release measurements against the probe's figures.

## The hard part

**The live scroll offset is not known in JS.** `ScrollView` writes the
destination once, and the runtime animates to it: a spring for the wheel, one
tween for a whole fling. `scroll.offset()` is therefore where the content
will end, not where it is, and no JS runs per frame. A list that mounts rows
around `offset()` mounts the rows at the destination and shows blank space
on the way there.

The list needs the offset that the next frame shows. Two ways to get it:

1. Read it back each frame while a track runs, as `ScrollView`'s `hold` does
   once per press from two bounding boxes. Native motion steps before the
   frame's callbacks, so the value read is the one the frame draws. No
   runtime change, but JS runs in every frame of a scroll.
2. The runtime reports it: an observable live offset, or only an event when
   the offset leaves a range that the list set. The second keeps JS out of
   the frames in which no row changes.

The recommendation is 2 with the range, to be confirmed in the plan step. The
live offset is also of use outside the list (a scrollbar, a header that
collapses).

**An unknown height moves the content.** A row's real height replaces an
estimate when the row is mounted. For a row above the viewport, the offset
has to change by the same amount in the same frame, or the content jumps.
During a fling this correction has to shift a running tween, both its
present value and its destination, without a restart. The transition engine
has no such operation (`Transitions::retarget` in
`alloy/src/rendertree/transitions.rs`): a write restarts a tween from the
current value, and a spring keeps its position and velocity and moves only
its destination.

## Involved

- `packages/core`: the headless part, beside `createScroll`. From the row
  count, the known and estimated sizes, the live offset and the viewport it
  gives the range to mount, the position of each row, the total size and the
  correction. No visual opinion, and tests without a window.
- `packages/components`: the list over it and over `ScrollView`'s gestures.
  `ScrollView`'s input handling has to be shared, not copied. Solid's
  `<Repeat count from>` mounts a range of indexes, but it ties a row to an
  index: whether a row must keep its state when an item is inserted above
  it decides between that and a keyed `<For>` over a slice.
- `alloy`, with its flux binding: the live offset or the range event, and the
  shift of a running scroll track.

Prior art to read for the plan: TanStack Virtual (a headless core with
measured rows and an offset correction, the nearest to this split), React
Native's `FlatList` and Shopify's FlashList, Flutter's slivers, and CSS
`content-visibility` and `overflow-anchor`.

## Related

- [router-per-entry-retention](router-per-entry-retention.md): back to a list
  screen restores its offset. With a virtualized list, the measured heights
  have to be kept with it, or the offset points at another row.
- [ffi-write-batching](ffi-write-batching.md): what one row costs to mount,
  and so how many rows a fling can mount per frame.
- [pixel-snap-scroll-and-js-motion](pixel-snap-scroll-and-js-motion.md): the
  same scroll tracks.
- [lit-list-cost](../notes/lit-list-cost.md): what the visible rows cost to
  draw. A virtualized list does not change that figure.

## Open questions

Each with the recommendation so far; the plan decides.

- The name: `List`, `VirtualList` or `FlatList`. `VirtualList`, because it
  says what differs from a `<For>` in a `ScrollView`.
- A component of its own, or an option on `ScrollView`: a component of its
  own. It takes data and a row function, where `ScrollView` takes any
  children.
- Reuse of the nodes of a row that leaves for a row that comes in: not in the
  first version. It leaks the state of one row into another. The measurement
  of a fling on the tablet can overturn this.
- Grids with several columns, and sticky section headers: not in the first
  version. The headless part must not rule them out.
- A chat list that starts at the end and stays there: the correction above
  covers rows added at the top. Whether "stay at the end" is an option or a
  policy the app writes against `range()`, as it is for `ScrollView` today:
  a policy.
