# ScrollView

A scrollable region; vertical by default, `horizontal` to flip. Both the wheel and dragging scroll the content: the drag activates after a small movement threshold along the scroll axis, also when it starts on a pressable (the press is cancelled and its feedback retracts), and keeps scrolling when the pointer leaves the box. Scrolling glides: the offset springs to each new target (250 ms, critically damped), so a wheel notch never jumps and a burst of notches reads as one motion; a dragging finger is tracked exactly, without the spring. A lift at speed flings: the content keeps moving from the finger's release speed and decays (iOS's deceleration), as one runtime-side animation to a projected destination, clamped to the range (it slows into an edge, no bounce). A finger landing on a moving list holds it where it is, a tap included. Any other scroll during a fling ends the fling and glides from there. The wheel counts from where the content is, `scrollBy` counts from where the fling was going.

```jsx
import { ScrollView, Text } from "@solidrt/components"
import { For } from "@solidrt/core"

<ScrollView layout={{ height: 300 }} style={{ backgroundColor: "#111", borderRadius: 8 }}>
  <For each={items()}>{(item) => <Text>{item}</Text>}</For>
</ScrollView>
```

`scrollRef` hands out the scroll handle from `createScroll`: `offset()` and `range()` (the largest reachable offset, refreshed each layout) are reactive, and so is `viewportSize()`; `position()` is where the content is drawn now, which differs from `offset()` (the destination) while a glide runs, and is a snapshot read; `scrollTo({ x, y, behavior })` and `scrollBy({ x, y, behavior })` clamp to the range, an omitted axis stays put, and `behavior: "instant"` writes without the spring (the web's word; `"auto"` and `"smooth"` are the default motion). `shiftBy({ x, y })` moves the offset together with the glide in flight, its velocity and its destination kept relative: the correction for content that changed size ahead of the viewport, so that what is on screen stays in place. Only the destination stops at 0: a glide that a shift moves past the start is painted there until it arrives. `onScroll={({ x, y }) => ...}` on the view reports `position()` in every frame in which it changed, before the frame is painted, so what depends on it (a header that collapses, a scroll bar) follows without a frame of delay. Scroll policies are written against the handle in the app. The focus navigation needs none: a control it focuses inside the view is scrolled into view by the view itself (see `createFocusNav`). A transcript that opens at its newest message and then follows growth, without yanking a reader who has scrolled back:

```tsx
let [scroll, setScroll] = createSignal<Scroll>()
createEffect(
  () => scroll()?.range(),
  (r, prev) =>
    untrack(() => {
      let s = scroll()
      if (!s || !r) return
      if (!prev || prev.y === 0) s.scrollTo({ y: Infinity, behavior: "instant" })
      else if (s.offset().y >= prev.y - 1) s.scrollTo({ y: Infinity })
    }),
)
<ScrollView scrollRef={setScroll}>...</ScrollView>
```

The range changes whenever the content or the viewport changes size. The first fill (nothing was scrollable before it, whether it mounted with the view or arrived a second later) lands instantly, as a chat opens at its end; after that the view follows the end only if it was at the previous end, and the spring makes that follow a glide. The handle arrives during mount, outside any reactive scope, so a signal setter can be passed as the ref; holding it in a signal lets the effect track its arrival. The offset is read untracked: the policy reacts to the range, not to every scroll.

A `scrollX`/`scrollY` entry in `transition` replaces the default spring: `transition={{ scrollY: { duration: 400, bounce: 0.2 } }}` (keep it a spring rather than a tween, because the wheel retargets mid-flight). The other entries animate the box itself and its background/border as on any component.

The offset moves the content by whole device pixels, under the spring and a fling too, as browsers scroll, so text stays crisp while it moves. `pixelSnap={false}` on the `ScrollView` turns the rounding off for the view and its content: the content then moves by fractions of a pixel, and text off the pixel grid is drawn softer (see `pixelSnap` in @solidrt/core).

A `ScrollView` mounts all of its content. For a list of hundreds of rows or more use `VirtualList`: it is a `ScrollView` that mounts only the rows near the viewport.

Long content needs no cache to scroll. Paint and the renderer visit only what the viewport shows, so a mounted list costs per frame what its visible part costs: thirty messages of rich text (2800 nodes: a view per block, spans for the styles) scroll at the display's rate on a mid-range 2020 tablet with nothing but the `ScrollView` around them. What a `repaintBoundary` adds there, measured on that tablet:

- `repaintBoundary` (a recording) on each finished item takes the item's own paint walk out of a scroll frame (the UI thread at 14 percent of a core against 18) and holds no memory beyond its drawing commands. The rate was held without it.
- `repaintBoundary="snapshot"` on each item keeps the item's pixels: width x height x display scale squared x 4 bytes, for as long as the item is mounted (thirty 760 pt wide messages at scale 1.5 held 108 MiB), and it does not lower the GPU time of text on a card, which is fill. Keep it for an item that is expensive to draw (a blurred shadow, a gradient, a large vector drawing); `get_gpu_resources` lists every snapshot texture under the label `snapshot` with its node and bytes.
- Never put `repaintBoundary="snapshot"` on the content of a long scroller. A snapshot holds its whole subtree as one texture, and over the GPU's texture limit (`limits.maxTextureSize`: 16384 px on that tablet, 10922 pt at its scale 1.5) the view paints as if it had no boundary; its tree record then reads `snapshotInline: true`.

The underlying geometry primitive `createScroll` is available from `@solidrt/core` for building custom scrollers.
