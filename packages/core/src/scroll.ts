// Headless scroll mechanism. This primitive owns the objective part of a
// scrollable region -- the offset and its clamping against the measured content
// and viewport sizes -- and nothing with a UI opinion. Wheel/drag input,
// momentum, scrollbars and styling are policy and belong to the component (the
// "skin") that composes this, the same way createTextEditorLayout backs TextInput.

import { createSignal, untrack } from "@solidjs/signals"
import { aimScroll, getLayoutBox, getScrollOffset, requestLayout, shiftScroll } from "./core"
import type { ScrollOffset } from "./types"
import { onBeforeRender, onLayout } from "./window"
import { warnOnce } from "./warn"

export type ScrollAxis = "vertical" | "horizontal" | "both"

export type { ScrollOffset }

/** The web's scroll behavior word, simplified: "instant" asks the skin for no
 * motion; "auto" (the default) and "smooth" both mean its usual motion, since
 * the default already animates. */
export type ScrollBehavior = "auto" | "instant" | "smooth"

/** Target of scrollTo/scrollBy. An omitted axis keeps its offset (scrollTo)
 * or moves by 0 (scrollBy). */
export type ScrollToOptions = { x?: number; y?: number; behavior?: ScrollBehavior }

export type ScrollOptions = {
  /** Which axes can scroll. Locked axes are pinned to 0. Default "vertical". */
  axis?: ScrollAxis
}

export type Scroll = {
  /** Current clamped offset, as a reactive accessor. Under the skin's motion
   * this is the destination; `position()` is where the content is drawn.
   * Held at the runtime's precision (32-bit floats, as every property), so
   * the two are equal at rest: a written 0.1 reads back as `Math.fround(0.1)`. */
  offset(): ScrollOffset
  /** Where the content is drawn now: the offset the viewport is painted at,
   * which differs from `offset()` while the skin's motion runs. A snapshot
   * read (`getScrollOffset` of the viewport), not reactive. */
  position(): ScrollOffset
  /** Largest reachable offset per axis (content overflow, 0 on a locked axis),
   * as a reactive accessor refreshed each layout. Watching it is how a scroll
   * policy learns that the content or the viewport changed size. */
  range(): ScrollOffset
  /** The viewport's size, as a reactive accessor refreshed each layout; zero
   * before the first one. */
  viewportSize(): { width: number; height: number }
  /** Behavior of the latest scrollTo/scrollBy, as a reactive accessor: the
   * skin reads it to withhold its motion for an instant write. Layout
   * re-clamps leave it alone. */
  behavior(): ScrollBehavior
  /** Scroll to an absolute offset, clamped to range: `Infinity` is the end.
   * Throws a TypeError for NaN, and so does scrollBy. */
  scrollTo(options: ScrollToOptions): void
  /** Scroll by a delta (positive moves content up/left), clamped to range. */
  scrollBy(options: ScrollToOptions): void
  /** Move the offset and any motion in flight by a delta, in the next paint:
   * the glide, its velocity and its destination move along, and nothing
   * starts or ends. For a correction when content ahead of the viewport
   * changed size, so that what is on screen stays in place. Leaves
   * `behavior()` alone. Only the destination stops at 0: motion that a shift
   * moves past the start is painted there, outside the range, until it
   * reaches its destination. The range, which the changed content moves too,
   * clamps the destination once that content is laid out. In an `onResize` or
   * `onLayout` handler that is within the frame, for a change this round
   * measured and for one the handler itself makes, and the order of the
   * handlers does not matter. Throws a TypeError for a delta that is not
   * finite. */
  shiftBy(delta: { x?: number; y?: number }): void
}

/**
 * Returns the scroll offset for a viewport node given its content node. The
 * offset is retained between frames and re-clamped in onLayout against the
 * current content-vs-viewport overflow, so the view stays valid when content
 * grows or shrinks (e.g. an offset that scrolled to the bottom snaps up when the
 * list gets shorter). scrollBy/scrollTo clamp against the most recently measured
 * range. Pure geometry: no input handling and no visual policy. Anything beyond
 * clamping (following a growing log, keeping an item in view) is a policy the
 * caller writes against `range()` and `offset()`.
 *
 * The viewport node is the clipping box (overflow hidden); the content node is
 * the inner wrapper that holds the children and takes their natural size. Apply
 * the returned offset to the viewport's scrollX/scrollY.
 */
export function createScroll(
  viewport: () => { id: number } | undefined,
  content: () => { id: number } | undefined,
  options: ScrollOptions = {},
): Scroll {
  let axis = options.axis ?? "vertical"
  let canX = axis === "horizontal" || axis === "both"
  let canY = axis === "vertical" || axis === "both"

  // Mirrors the offset signal, whose writes are not readable until the
  // flush, so that two scrolls in one batch add up.
  let latest: ScrollOffset = { x: 0, y: 0 }
  let [offset, setOffset] = createSignal<ScrollOffset>(latest)
  // Offsets are kept as the runtime holds them (f32): the destination it
  // answers with then equals the offset, and the value a skin writes back to
  // the props is the one the view is already heading for.
  let write = (x: number, y: number) => {
    let next = { x: Math.fround(x), y: Math.fround(y) }
    if (next.x === latest.x && next.y === latest.y) return
    setOffset(next)
    latest = next
  }
  // The offset the view's own destination is known to be, by what the last
  // shift answered.
  let aimed: ScrollOffset | undefined
  // What the props may have failed to tell the view, until `aim` has looked:
  // a skin's prop is not written again at the value it last had. After a
  // shift the view heads elsewhere than that value, and an instant scroll to
  // the value a glide heads for has the rest of the glide to skip.
  let shifted = false
  let jumped = false
  let [range, setRange] = createSignal<ScrollOffset>({ x: 0, y: 0 })
  let [viewportSize, setViewportSize] = createSignal({ width: 0, height: 0 })
  let [behavior, setBehavior] = createSignal<ScrollBehavior>("auto")
  // Mirrors the signal: a setter's value is not readable until the flush, and
  // two writes in one batch must still compare against the latest.
  let lastBehavior: ScrollBehavior = "auto"

  // A scroll viewport with no explicit main-axis size resolves to 0 in flex
  // layout and its content silently vanishes - a classic trap (maxHeight alone
  // does not size it either). Detect it at measure time and warn once, from
  // the component that built the scroller (warnOnce captures its stack here).
  let warnCollapsed = warnOnce()

  // Last measured overflow, refreshed each layout. scrollBy/scrollTo clamp
  // against these between layouts; onLayout re-clamps once new sizes are known.
  // Kept as plain values beside the `range` signal because a signal write is
  // not readable until the flush, and clamping needs the number now.
  let maxX = 0
  let maxY = 0

  let clamp = (x: number, y: number): ScrollOffset => ({
    x: canX ? Math.max(0, Math.min(x, maxX)) : 0,
    y: canY ? Math.max(0, Math.min(y, maxY)) : 0,
  })

  // From a round's measurement to the end of the round: the offset as it would
  // be without that measurement's clamp. A shift in between may be for the
  // very change that was measured, a row that shrank, and the clamp has then
  // taken part of it already: it counts from here instead.
  let unclamped: ScrollOffset | undefined
  // A shift since the last publish pass. Made in a round, it may be for a
  // change that only the next round lays out (a handler that inserts rows and
  // shifts by their size), so this round's range is not the one to clamp it
  // to: the next one's is.
  let fresh = false

  // NaN has no place in the range and equals nothing, itself included.
  let set = (api: string, x: number, y: number, b: ScrollBehavior = "auto") => {
    if (Number.isNaN(x) || Number.isNaN(y)) {
      throw new TypeError(`${api}: x and y must be numbers, got ${x}, ${y}`)
    }
    let to = clamp(x, y)
    write(to.x, to.y)
    if (unclamped) unclamped = latest
    if (b === "instant") jumped = true
    if (b !== lastBehavior) {
      lastBehavior = b
      setBehavior(b)
    }
  }

  onLayout(() => {
    unclamped = undefined
    let vp = viewport()
    let ct = content()
    if (!vp || !ct) return
    // Layout boxes: the units the offset is in, whatever scale or designSize
    // fit is on the views. Null while hidden, which keeps the last range.
    let vb = getLayoutBox(vp)
    let cb = getLayoutBox(ct)
    if (!vb || !cb) return
    let size = viewportSize()
    if (size.width !== vb.width || size.height !== vb.height)
      setViewportSize({ width: vb.width, height: vb.height })
    let zeroY = canY && vb.height === 0 && cb.height > 0
    let zeroX = canX && vb.width === 0 && cb.width > 0
    if (zeroY || zeroX) {
      let axisName = zeroY ? "height" : "width"
      warnCollapsed(
        `Scroll container resolved to ${axisName} 0, so its content is invisible. ` +
          `Give it an explicit ${axisName} or flex; maxHeight/maxWidth alone does not size it.`,
      )
    }
    maxX = Math.fround(Math.max(0, cb.width - vb.width))
    maxY = Math.fround(Math.max(0, cb.height - vb.height))
    let r = range()
    let rx = canX ? maxX : 0
    let ry = canY ? maxY : 0
    if (r.x !== rx || r.y !== ry) setRange({ x: rx, y: ry })
    unclamped = latest
    if (fresh) return
    let to = clamp(latest.x, latest.y)
    write(to.x, to.y)
  })

  // The publish pass runs behind every flush of a frame, when the props are
  // written: see that the view heads for the offset, and write what the
  // props left out.
  let aim = () => {
    if (!(shifted || jumped) || untrack(offset) !== latest) return
    let vp = viewport()
    let at = vp && getScrollOffset(vp)
    let to = vp && shiftScroll(vp, 0, 0)
    if (vp && at && to) {
      let left = (at: number, to: number, offset: number) =>
        to === offset ? jumped && at !== offset : shifted
      if (canX && left(at.x, to.x, latest.x)) aimScroll(vp, "scrollX", latest.x)
      if (canY && left(at.y, to.y, latest.y)) aimScroll(vp, "scrollY", latest.y)
    }
    shifted = false
    jumped = false
  }
  onBeforeRender(
    () => {
      unclamped = undefined
      if (fresh) {
        fresh = false
        let vp = viewport()
        let to = clamp(latest.x, latest.y)
        // With nothing else to lay out there would be no next round.
        if (vp && (to.x !== latest.x || to.y !== latest.y)) requestLayout(vp)
      }
      aim()
    },
    { publish: true },
  )

  return {
    offset,
    position: () => {
      let vp = viewport()
      return (vp && getScrollOffset(vp)) || offset()
    },
    range,
    viewportSize,
    behavior,
    scrollTo: (o) => set("scrollTo", o.x ?? latest.x, o.y ?? latest.y, o.behavior),
    scrollBy: (o) => set("scrollBy", latest.x + (o.x ?? 0), latest.y + (o.y ?? 0), o.behavior),
    shiftBy: (d) => {
      let { x = 0, y = 0 } = d
      if (!Number.isFinite(x) || !Number.isFinite(y)) {
        throw new TypeError(`shiftBy: the delta must be finite numbers, got ${x}, ${y}`)
      }
      let dx = canX ? x : 0
      let dy = canY ? y : 0
      if (dx === 0 && dy === 0) return
      if (unclamped && unclamped !== latest) {
        // Back to before this round's clamp; the next round clamps the sum.
        // A flush in between has sent the view to the clamped offset.
        if (untrack(offset) === latest) aimed = undefined
        latest = unclamped
        setOffset(latest)
      }
      // A view that heads for the offset answers with the offset to go on
      // with, bit for bit, so that the props write it back without starting a
      // motion. That holds with no scroll of this batch waiting to reach the
      // view, however many shifts are. With one, the view's motion is shifted
      // all the same, and the write that follows aims it at the new offset.
      // A flush since the last frame may have left the view behind: `aim` first.
      aim()
      let heading = aimed === latest || untrack(offset) === latest
      let vp = viewport()
      let to = vp && shiftScroll(vp, dx, dy)
      if (heading && to) {
        write(canX ? to.x : 0, canY ? to.y : 0)
        aimed = latest
      } else {
        write(Math.max(0, latest.x + dx), Math.max(0, latest.y + dy))
      }
      shifted = true
      fresh = true
      if (unclamped) unclamped = latest
    },
  }
}
