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
 * list gets shorter). What counts is the last layout of a frame: content that is
 * short in one round of the handlers and long again in the next, as a child is
 * that measures itself, leaves the offset where it was. scrollBy/scrollTo clamp
 * against the most recently measured range. Pure geometry: no input handling and
 * no visual policy. Anything beyond clamping (following a growing log, keeping
 * an item in view) is a policy the caller writes against `range()` and
 * `offset()`.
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

  let clampX = (x: number) => (canX ? Math.max(0, Math.min(x, maxX)) : 0)
  let clampY = (y: number) => (canY ? Math.max(0, Math.min(y, maxY)) : 0)

  // An axis whose offset a layout of this frame cut to the range, until the
  // frame is over: the offset it had, and what moved it since. Each later round
  // of the frame starts over from that offset, not from what was left of it, so
  // that only the last round counts. Motion to it is aimed twice then: a spring
  // goes on as it was, a timed curve starts again from where it is.
  type Move = { by: number } | { shift: number }
  type Cut = { from: number; moves: Move[] }
  let cutX: Cut | null = null
  let cutY: Cut | null = null
  let cutThisFrame = false
  // The offset of an axis without the last clamp. A scroll counts from the
  // range, a shift does not: it may be for the very change that made the cut.
  let uncut = (cut: Cut | null, at: number, clamp: (v: number) => number): number =>
    cut
      ? cut.moves.reduce(
          (at, move) =>
            "by" in move
              ? clamp(clamp(at) + move.by)
              : Math.max(0, Math.fround(at + Math.fround(move.shift))),
          cut.from,
        )
      : at
  // From a round's measurement to the end of the round. A shift in between may
  // be for the very change that was measured, a row that shrank, and the clamp
  // has then taken part of it already: it counts from the offset before it.
  let measured = false
  // A shift since the last publish pass. Made in a round, it may be for a
  // change that only the next round lays out (a handler that inserts rows and
  // shifts by their size), so this round's range is not the one to clamp it
  // to: the next one's is.
  let fresh = false

  // NaN has no place in the range and equals nothing, itself included.
  let set = (api: "scrollTo" | "scrollBy", x: number, y: number, b: ScrollBehavior = "auto") => {
    if (Number.isNaN(x) || Number.isNaN(y)) {
      throw new TypeError(`${api}: x and y must be numbers, got ${x}, ${y}`)
    }
    // An axis that stays where it is keeps a shift that is still to be laid out.
    write(x === latest.x ? x : clampX(x), y === latest.y ? y : clampY(y))
    if (b === "instant") jumped = true
    if (b !== lastBehavior) {
      lastBehavior = b
      setBehavior(b)
    }
  }

  onLayout(() => {
    measured = false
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
    measured = true
    let x = uncut(cutX, latest.x, clampX)
    let y = uncut(cutY, latest.y, clampY)
    if (fresh) return write(x, y)
    if (clampX(x) !== x) cutX ??= { from: x, moves: [] }
    if (clampY(y) !== y) cutY ??= { from: y, moves: [] }
    if ((cutX || cutY) && !cutThisFrame) {
      cutThisFrame = true
      let frameOver = onBeforeRender(() => {
        cutX = null
        cutY = null
        cutThisFrame = false
        frameOver()
      })
    }
    write(clampX(x), clampY(y))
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
      measured = false
      if (fresh) {
        fresh = false
        let vp = viewport()
        let inside = clampX(latest.x) === latest.x && clampY(latest.y) === latest.y
        // With nothing else to lay out there would be no next round.
        if (vp && !inside) requestLayout(vp)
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
    scrollTo: (o) => {
      set("scrollTo", o.x ?? latest.x, o.y ?? latest.y, o.behavior)
      // An axis that the call names is where the app wants it.
      if (o.x !== undefined) cutX = null
      if (o.y !== undefined) cutY = null
    },
    scrollBy: (o) => {
      let { x = 0, y = 0 } = o
      // In the round of a cut as `uncut` does it: from the range, though a
      // shift went past it.
      let fromX = measured && cutX && x !== 0 ? clampX(latest.x) : latest.x
      let fromY = measured && cutY && y !== 0 ? clampY(latest.y) : latest.y
      set("scrollBy", fromX + x, fromY + y, o.behavior)
      if (x !== 0) cutX?.moves.push({ by: x })
      if (y !== 0) cutY?.moves.push({ by: y })
    },
    shiftBy: (d) => {
      let { x = 0, y = 0 } = d
      if (!Number.isFinite(x) || !Number.isFinite(y)) {
        throw new TypeError(`shiftBy: the delta must be finite numbers, got ${x}, ${y}`)
      }
      let dx = canX ? x : 0
      let dy = canY ? y : 0
      if (dx === 0 && dy === 0) return
      let x0 = measured ? uncut(cutX, latest.x, clampX) : latest.x
      let y0 = measured ? uncut(cutY, latest.y, clampY) : latest.y
      if (x0 !== latest.x || y0 !== latest.y) {
        // Back to before this round's clamp; the next round clamps the sum.
        write(x0, y0)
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
      let painted = vp && getScrollOffset(vp)
      let to = vp && shiftScroll(vp, dx, dy)
      if (heading && to) {
        write(canX ? to.x : 0, canY ? to.y : 0)
        aimed = latest
      } else {
        // The sum as the view makes it, so that it is not aimed again for a last bit.
        write(Math.max(0, latest.x + Math.fround(dx)), Math.max(0, latest.y + Math.fround(dy)))
      }
      // Behind a cut the sum is held to the range of this layout: past it there
      // is nothing to show, and `uncut` knows the rest for the next round's. A
      // glide has not come that far, and would start again.
      if (measured && painted) {
        let { x, y } = untrack(offset)
        write(
          cutX && painted.x === x ? clampX(latest.x) : latest.x,
          cutY && painted.y === y ? clampY(latest.y) : latest.y,
        )
      }
      if (dx !== 0) cutX?.moves.push({ shift: dx })
      if (dy !== 0) cutY?.moves.push({ shift: dy })
      shifted = true
      fresh = true
    },
  }
}
