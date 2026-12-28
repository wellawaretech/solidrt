---
title: Content that gets shorter under a scroll shows a blank band
description: When the content of a ScrollView gets shorter near its end while the view glides, or just after a wheel, the painted offset lies past the new range and the view glides back over an empty area for up to 14 frames; browsers clamp the painted offset at once. Decide to do the same, for every ScrollView.
created: 2026-12-28
---

# Content that gets shorter under a scroll shows a blank band

Found by the reviews of [virtualized-list](../done/virtualized-list.md). It is
the same in a plain `ScrollView` with a `<For>`, and older than that item.

- After a wheel to the end, removing the last six rows leaves 320 px blank, which
  closes over 14 frames.
- A row that moves to the end, or rows removed near the end, under a glide: 135
  to 390 px blank for one or two frames.

`createScroll` clamps `offset()`, the destination, in the layout that has the
shorter content. The view still declares its transition, so the painted offset
glides to it.

Recommendation: clamp the painted offset in that layout, as browsers do. The
motion then goes on from the edge or ends there. The maintainer has not decided
it yet. `scroll.ts` and the view's scroll tracks (alloy) are the places. A rubber
band, if there is ever one, is a motion that asks for the space past the end; it
is not this.
