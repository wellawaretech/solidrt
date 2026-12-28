import {
  callRef,
  createMemo,
  createPan,
  createScroll,
  createSignal,
  onCleanup,
  untrack,
} from "@solidrt/core"
import type {
  InputProps,
  LayoutProps,
  PointerEvent,
  Scroll,
  ScrollAxis,
  ScrollOffset,
  TransitionCurve,
  TransitionEndEvent,
  WheelEvent,
} from "@solidrt/core"
import type {
  StyleProps,
  TransitionProps,
  TransitionScrollProp,
  TransitionStyleProp,
  TransitionViewProp,
} from "./types"
import { splitTransition, transitionEndFor } from "./types"
import { registerScrollViewport } from "./focus-nav"
import { POINTER_KEYS, ROOT_STYLE_KEYS, addSet } from "./root-props"

export interface ScrollViewProps
  extends
    InputProps,
    TransitionProps<TransitionViewProp | TransitionStyleProp | TransitionScrollProp> {
  children?: any
  ref?: (node: { id: number }) => void
  layout?: LayoutProps
  style?: StyleProps
  /** Scroll the horizontal axis instead of the vertical one. */
  horizontal?: boolean
  /** Receives the scroll handle (offset, range, scrollTo) for driving the view
   * from app code; scroll policies such as following a growing log are written
   * against it. Called during mount, outside any reactive scope, so a signal
   * setter can be passed directly. */
  scrollRef?: (scroll: Scroll) => void
  /** The offset the content is drawn at, in every frame in which it changed:
   * the steps of a glide and a fling too, where `offset()` of the handle is
   * their destination. Runs before the frame's paint. */
  onScroll?: (offset: ScrollOffset) => void
}

// A scrollable region. The outer box carries layout/style/transform and the
// optional background and border; inside it a clipping viewport (overflow
// hidden) holds a content wrapper that takes the children's natural size. The
// offset from createScroll translates the content via scrollX/scrollY. Wheel
// and drag map to scroll deltas: positive moves the content up/left, so
// dragging a finger up reveals content below (natural scrolling). The drag is
// a pan recognizer: it activates on movement slop along the scroll axis,
// stealing the pointer from a pressable the drag started on (its press
// feedback retracts), and keeps scrolling when the pointer leaves the box.
//
// Motion: the offset is written as a target and the runtime springs to it,
// so a wheel tick glides instead of jumping and a burst of ticks retargets
// one continuous motion. While a finger drags, the spring is withdrawn from
// the viewport declaration so the content tracks the finger exactly. A lift
// at speed flings: the pan's release velocity projects ONE destination
// (the distance an exponential decay covers, clamped to the range) written
// under a tween whose curve is that decay, so the runtime animates the
// whole glide and no JS runs per frame (okf/notes/app-structure-performance.md).
// A finger landing on a moving list holds it where it is: the offset the
// content is drawn at (scroll.position()) is written instantly, since the
// JS-side offset is the destination. A `scrollX`/`scrollY`
// entry in the `transition` prop replaces the default spring; the fling
// tween is the component's own.
const SCROLL_SPRING = { duration: 250 }
// Momentum after a fling: velocity decay in e-foldings per second (iOS's
// normal deceleration rate of 0.998 per ms). A fling travels its release
// speed over this.
const MOMENTUM_DECAY = 2
// The curve a fling glides on: the cubic-bezier closest to an exponential
// decay (within 0.4% of the distance) when timed as below.
const MOMENTUM_CURVE = [0.15, 1, 0.36, 1] satisfies TransitionCurve
// The tween's length, ms: the curve leaves at slope y1/x1, so over this
// length the glide leaves at exactly the release speed and decays at
// MOMENTUM_DECAY. Constant on purpose: a faster fling travels farther, not
// longer, as a decay does; the tail is sub-pixel.
const MOMENTUM_MS = Math.round((MOMENTUM_CURVE[1] / MOMENTUM_CURVE[0] / MOMENTUM_DECAY) * 1000)
// A read-back offset this close to the written one means nothing is in
// flight: no instant write.
const LIVE_EPSILON = 0.5

export function ScrollView(props: ScrollViewProps) {
  let viewport: { id: number } | undefined
  let content: { id: number } | undefined
  let [dragging, setDragging] = createSignal(false)
  // A fling's tween is declared while it runs: cleared by its end, by the next
  // finger, and by whatever else scrolls (`handle`).
  let [fling, setFling] = createSignal(false)

  // The axis is set at creation.
  let axis: ScrollAxis = untrack(() => props.horizontal) ? "horizontal" : "vertical"
  let scroll = createScroll(
    () => viewport,
    () => content,
    { axis },
  )
  // What the wheel, the app and the focus navigation scroll with. A shift is
  // none of these: a fling goes on over content that changes size.
  let handle: Scroll = {
    ...scroll,
    scrollTo: (options) => {
      setFling(false)
      scroll.scrollTo(options)
    },
    scrollBy: (options) => {
      setFling(false)
      scroll.scrollBy(options)
    },
  }
  callRef(() => props.scrollRef, handle)
  // The focus navigation brings a control it focuses in the viewport into
  // view; registered from the viewport's ref, released with the component.
  let unregister: (() => void) | undefined
  onCleanup(() => unregister?.())

  // Content follows the finger: it moves opposite to scroll offsets, which
  // grow toward the bottom/right. The lift's velocity (parent-frame px/s,
  // zero for a rested finger) becomes the fling's destination.
  let pan = createPan({
    axis,
    onPanStart: () => setDragging(true),
    onPanMove: (dx, dy) => scroll.scrollBy({ x: -dx, y: -dy }),
    onPanEnd: (v) => {
      setDragging(false)
      let speed = props.horizontal ? v.vx : v.vy
      if (speed === 0) return
      let cur = scroll.offset()
      let range = scroll.range()
      let now = props.horizontal ? cur.x : cur.y
      let dest = Math.max(
        0,
        Math.min(now - speed / MOMENTUM_DECAY, props.horizontal ? range.x : range.y),
      )
      if (dest === now) return
      setFling(true)
      scroll.scrollTo(props.horizontal ? { x: dest } : { y: dest })
    },
    // The content stays where the finger left it: nothing flings.
    onPanCancel: () => setDragging(false),
  })
  // A finger landing (any down, a tap included) holds a moving list where
  // it is: the offset it is drawn at is written instantly, dropping the
  // fling or spring in flight. Nothing is written when nothing moves.
  let hold = (e: PointerEvent) => {
    setFling(false)
    let live = scroll.position()
    let written = scroll.offset()
    if (
      Math.abs(live.x - written.x) > LIVE_EPSILON ||
      Math.abs(live.y - written.y) > LIVE_EPSILON
    ) {
      scroll.scrollTo({ x: live.x, y: live.y, behavior: "instant" })
    }
    pan.handlers.onPointerDown(e)
  }
  let settled = (e: TransitionEndEvent) => {
    if (e.property === "scrollX" || e.property === "scrollY") setFling(false)
    transitionEndFor("root", props.onTransitionEnd)?.(e)
  }

  let onWheel = (e: WheelEvent) => {
    // A plain mouse wheel only emits deltaY. On a horizontal scroller, route that
    // vertical delta to the x axis so the wheel still scrolls it (trackpads that
    // emit deltaX take precedence).
    let by = props.horizontal ? { x: e.deltaX || e.deltaY, y: 0 } : { x: e.deltaX, y: e.deltaY }
    if (!fling()) return handle.scrollBy(by)
    // The wheel stops a fling, as a finger does: it scrolls from where the
    // content is, not from where the fling was going.
    let { x, y } = scroll.position()
    handle.scrollTo({ x: x + by.x, y: y + by.y })
  }

  // The viewport owns the scroll offset, the outer box everything else: a
  // scrollX/scrollY entry is lifted out of the root declaration so that a
  // shared `all` does not animate opacity twice (outer times viewport).
  let split = () => {
    let t = splitTransition(props.transition)
    if (t.root == null || typeof t.root === "string") return { ...t, viewport: t.root }
    let { scrollX, scrollY, ...rest } = t.root as Record<string, unknown>
    let viewport: Record<string, unknown> = {}
    if (scrollX !== undefined) viewport.scrollX = scrollX
    if (scrollY !== undefined) viewport.scrollY = scrollY
    if (rest.all !== undefined) viewport.all = rest.all
    return {
      ...t,
      root: Object.keys(rest).length ? (rest as typeof t.root) : undefined,
      viewport: Object.keys(viewport).length ? (viewport as typeof t.root) : undefined,
    }
  }
  // The viewport's declaration: the user's scroll entries over the default
  // spring, the fling tween over both while a fling runs. During a drag,
  // and while the latest programmatic write asked for no motion (scrollTo
  // behavior "instant"), the scroll entries go, and a user `all` narrows to
  // the one other property the viewport writes (clipRadius) so it cannot
  // put a spring back under the finger or the instant write.
  let viewportTransition = () => {
    let user = split().viewport
    let entries: Record<string, unknown> =
      typeof user === "string" ? { all: user } : { ...(user ?? {}) }
    if (dragging() || scroll.behavior() === "instant") {
      let { scrollX, scrollY, all, ...rest } = entries
      if (all !== undefined) rest.clipRadius = all
      return Object.keys(rest).length ? rest : null
    }
    if (fling()) {
      let momentum = { duration: MOMENTUM_MS, curve: MOMENTUM_CURVE }
      return { ...entries, scrollX: momentum, scrollY: momentum }
    }
    return { scrollX: SCROLL_SPRING, scrollY: SCROLL_SPRING, ...entries }
  }
  // Apart from the offset, which a drag writes in every frame: what the
  // viewport takes from the props is read, and set, when it changes.
  let steady = createMemo(() => ({
    clipRadius: props.style?.borderRadius,
    transition: viewportTransition(),
    onScroll: props.onScroll,
    direction: props.horizontal ? ("row" as const) : ("column" as const),
  }))
  let hasBackground = () =>
    props.style?.backgroundColor != null || props.style?.borderRadius != null
  let hasBorder = () => (props.style?.borderWidth ?? 0) > 0

  // The declaration first: props apply in order, and a value in the same
  // update animates under it.
  let root = () => {
    let set = {
      transition: split().root,
      onTransitionEnd: transitionEndFor("root", props.onTransitionEnd),
      ...props.layout,
      pixelSnap: props.pixelSnap,
    }
    addSet(set, props.style, ROOT_STYLE_KEYS)
    return addSet(set, props, POINTER_KEYS)
  }

  return (
    <view ref={(n: { id: number }) => callRef(() => props.ref, n)} {...root()}>
      {hasBackground() ? (
        <d-rect
          transition={split().background}
          onTransitionEnd={transitionEndFor("background", props.onTransitionEnd)}
          color={props.style?.backgroundColor ?? "transparent"}
          radius={props.style?.borderRadius}
        />
      ) : null}
      {/* transition before scrollX/scrollY: props apply in source order, and
          an instant write needs the withdrawn declaration to land before the
          value in the same flush, or the value starts a spring anyway. */}
      <view
        ref={(n: { id: number }) => {
          viewport = n
          unregister = registerScrollViewport(n.id, handle)
        }}
        flex={1}
        overflow="hidden"
        clipRadius={steady().clipRadius}
        flexDirection={steady().direction}
        transition={steady().transition}
        onTransitionEnd={settled}
        onScroll={steady().onScroll}
        scrollX={scroll.offset().x}
        scrollY={scroll.offset().y}
        onPointerDown={hold}
        onPointerMove={pan.handlers.onPointerMove}
        onPointerUp={pan.handlers.onPointerUp}
        onPointerCancel={pan.handlers.onPointerCancel}
        onWheel={onWheel}
      >
        <view
          ref={(n: { id: number }) => (content = n)}
          flexShrink={0}
          flexDirection={steady().direction}
        >
          {props.children}
        </view>
      </view>
      {hasBorder() ? (
        <d-rect
          drawStyle="stroke"
          transition={split().border}
          onTransitionEnd={transitionEndFor("border", props.onTransitionEnd)}
          color={props.style?.borderColor ?? "transparent"}
          strokeWidth={props.style?.borderWidth}
          radius={props.style?.borderRadius}
        />
      ) : null}
    </view>
  )
}
