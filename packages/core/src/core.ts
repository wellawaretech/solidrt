import * as tree from "flux:rendertree"
import type { TextureId } from "flux:gpu"
import { createSignal, getOwner, onCleanup } from "@solidjs/signals"
import { on } from "sol:events"
import type { ScrollOffset } from "./types"

let handlers = new Map<number, Map<string, Function>>()

// Handler presence mirrored into the render tree, so the runtime can skip
// building pointer deliveries that would reach nobody (moves over static
// content are the flood case) and watches the size and the scroll offset of
// the elements that ask for it and of no other. Bits match alloy's
// EventInterest (rendertree/hit.rs); keep the two in sync. Down, up and
// cancel are recorded but the runtime never gates them: focus and gesture
// side effects hang off them regardless of handlers.
const MOVE_BIT = 1
const HANDLER_INTEREST: Record<string, number> = {
  onPointerMove: MOVE_BIT,
  onPointerDown: 2,
  onPointerUp: 4,
  onPointerEnter: 8,
  onPointerLeave: 16,
  onWheel: 32,
  onPointerCancel: 64,
  onResize: 128,
  onScroll: 256,
}

let interests = new Map<number, number>()

function syncInterest(nodeId: number): void {
  let mask = 0
  let nodeHandlers = handlers.get(nodeId)
  if (nodeHandlers) for (let name of nodeHandlers.keys()) mask |= HANDLER_INTEREST[name] ?? 0
  // Ambient onPointerMove subscribers park a move bit on the window root: it
  // sits on every hit path, so moves keep emitting wherever the pointer is.
  if (nodeId === interestRoot && globalMoveSubs.size > 0) mask |= MOVE_BIT
  if ((interests.get(nodeId) ?? 0) === mask) return
  if (mask === 0) interests.delete(nodeId)
  else interests.set(nodeId, mask)
  tree.setEventInterest(nodeId, mask)
}

/**
 * A pointer fact with no per-node fields: window coordinates plus pointer
 * identity and modifiers. `target` is the deepest node under the pointer
 * (0 when nothing is hit). `timeStamp` and `predicted` are
 * `PointerEvent`'s.
 */
export interface GlobalPointerEvent {
  timeStamp: number
  predicted: boolean
  clientX: number
  clientY: number
  target: number
  pointerId: number
  pointerType: "mouse" | "touch" | "pen" | (string & {})
  shiftKey: boolean
  ctrlKey: boolean
  altKey: boolean
  metaKey: boolean
}

let globalMoveSubs = new Set<(e: GlobalPointerEvent) => void>()
let globalMoveUnsub: (() => void) | null = null
// The window root's node id while a window is attached (see attachWindow):
// where the ambient move-interest bit lands.
let interestRoot: number | null = null

/**
 * Observe every pointer move, unattached to any node - for ambient tracking
 * (cursor followers, idle detection, overlays). Element interaction belongs
 * in per-node handlers: they carry exact local coordinates, and during a drag
 * moves already follow the frozen down-path off-element. Cleans up with the
 * owning scope; also returns its unsubscribe.
 */
export function onPointerMove(fn: (e: GlobalPointerEvent) => void): () => void {
  globalMoveSubs.add(fn)
  if (globalMoveSubs.size === 1) {
    globalMoveUnsub = on("pointerMove", (raw: any) => {
      let e: GlobalPointerEvent = {
        timeStamp: raw.timeStamp,
        predicted: raw.predicted,
        clientX: raw.clientX,
        clientY: raw.clientY,
        target: raw.target,
        pointerId: raw.pointerId,
        pointerType: raw.pointerType,
        shiftKey: raw.shiftKey,
        ctrlKey: raw.ctrlKey,
        altKey: raw.altKey,
        metaKey: raw.metaKey,
      }
      // Copy first: a subscriber may unsubscribe (itself or others) mid-dispatch.
      for (let sub of [...globalMoveSubs]) sub(e)
    })
    if (interestRoot != null) syncInterest(interestRoot)
  }
  let cleanup = () => {
    if (!globalMoveSubs.delete(fn)) return
    if (globalMoveSubs.size === 0) {
      globalMoveUnsub?.()
      globalMoveUnsub = null
      if (interestRoot != null) syncInterest(interestRoot)
    }
  }
  if (getOwner()) onCleanup(cleanup)
  return cleanup
}

// Called by attachWindow with the window root's id (null on teardown). No
// interest write on clear: the root node is being destroyed with its window,
// and cleanupNode drops the cached mask.
export function setInterestRoot(nodeId: number | null): void {
  interestRoot = nodeId
  if (nodeId != null) syncInterest(nodeId)
}

export function setEventHandler(nodeId: number, name: string, fn: Function | null | undefined): void {
  if (fn == null) {
    handlers.get(nodeId)?.delete(name)
    if (name in HANDLER_INTEREST) syncInterest(nodeId)
    return
  }
  let nodeHandlers = handlers.get(nodeId)
  if (!nodeHandlers) {
    nodeHandlers = new Map()
    handlers.set(nodeId, nodeHandlers)
  }
  nodeHandlers.set(name, fn)
  if (name in HANDLER_INTEREST) syncInterest(nodeId)
}

export function getEventHandler(nodeId: number, name: string): Function | undefined {
  return handlers.get(nodeId)?.get(name)
}

// Cleans up every per-node registry entry (handlers, focus candidacy, text
// hints) when a node is destroyed.
export function cleanupNode(nodeId: number): void {
  handlers.delete(nodeId)
  // No setEventInterest call: the tree node is being destroyed with us.
  interests.delete(nodeId)
  focusables.delete(nodeId)
  textHints.delete(nodeId)
}

// Per-node IME hints, declared by the `textInputHints` prop (renderer.ts)
// and read when the node's text session starts.
let textHints = new Map<number, tree.TextInputHints>()

export function setTextInputHints(nodeId: number, hints: tree.TextInputHints | null | undefined): void {
  if (hints == null) textHints.delete(nodeId)
  else textHints.set(nodeId, hints)
}

// Currently-focused node id and text-session state. Each is a plain field
// paired with a signal: signal writes flush on the microtask, so a read
// through the signal alone is stale within the very dispatch that wrote it -
// and focus logic reads what it just moved (a tap handler focusing a field,
// then the dispatcher deciding on that focus). The plain field is the
// always-current truth; the signal exists only to make tracked scopes re-run.
// Reset across engine reloads for free: the JS environment is rebuilt.
let focusedNodeId: number | null = null
let [trackFocusedNode, setFocusedNodeSignal] = createSignal<number | null>(null)
let textInputActiveNow = false
let [trackTextInputActive, setTextInputActiveSignal] = createSignal(false)

/**
 * The focused node id, or null - as a reactive accessor: read it inside a
 * tracked scope (JSX, memo, effect) to re-run when focus moves; any read
 * (including in the same dispatch as a setFocus) sees the current value.
 * setFocus is the only writer.
 */
export function focusedNode(): number | null {
  trackFocusedNode()
  return focusedNodeId
}

/**
 * Whether a text-entry session is active on the focused node (text events
 * flowing; the on-screen keyboard up, where one is used), as a reactive
 * accessor. Distinct from focus: a field focused by navigation is not
 * editing until a tap or startTextInput() begins the session. Lets a text
 * field tell its focused and editing states apart (Enter starts editing in
 * the former, submits in the latter).
 */
export function textInputActive(): boolean {
  trackTextInputActive()
  return textInputActiveNow
}

// The native window outlives engine reloads, so a previous session may have
// left its text input active; assert the known boot state.
tree.setTextInputActive(false)

// Facts for the text-session policy, from the sticky inputDevices event
// (init + hotplug). Conservative defaults until it arrives: assume a screen
// keyboard could appear, so an eager session start is never visibly wrong.
let screenKeyboard = true
let physicalKeyboard = false
on("inputDevices", (d: { keyboard?: boolean; screenKeyboard?: boolean }) => {
  physicalKeyboard = !!d.keyboard
  screenKeyboard = !!d.screenKeyboard
  // Facts can arrive after a node was focused (boot ordering) or change under
  // it (keyboard hotplug): re-evaluate the eager session so e.g. a
  // mount-focused terminal starts receiving text without a tap.
  syncTextInput(textInputEligible() && (textInputActive() || textInputInvisible()))
})

// Focus candidacy, declared by the `focusable` prop (routed in renderer.ts).
// Candidacy only: navigation schemes enumerate candidates and move focus
// themselves via setFocus.
let focusables = new Set<number>()

export function setFocusable(nodeId: number, focusable: boolean): void {
  if (focusable) focusables.add(nodeId)
  else focusables.delete(nodeId)
}

// Every node declaring `focusable`, mounted or not. The app-facing list,
// getFocusables in renderer.ts, keeps the ones in the shown window.
export function focusCandidates(): Iterable<number> {
  return focusables
}

function textInputEligible(): boolean {
  return focusedNodeId != null && getEventHandler(focusedNodeId, "onTextInput") != null
}

// Whether starting a text session shows nothing on screen: the platform has
// no screen keyboard, or a physical keyboard is attached (the runtime keeps
// the screen keyboard down natively then too). Invisible sessions start
// eagerly at focus, so desktops and keyboard-equipped devices deliver text
// from the moment a node is focused; visible ones wait for an interaction so
// a keyboard never appears without one (the pointerDown dispatch in
// window.ts, or an explicit startTextInput).
function textInputInvisible(): boolean {
  return !screenKeyboard || physicalKeyboard
}

// The node whose session is running: a session that stays active while focus
// hops between text fields must restart on the new node so its IME hints
// (keyboard type, capitalization) take effect.
let sessionNodeId: number | null = null

function syncTextInput(active: boolean): void {
  let target = active ? focusedNodeId : null
  if (active === textInputActiveNow && target === sessionNodeId) return
  textInputActiveNow = active
  sessionNodeId = target
  setTextInputActiveSignal(active)
  if (active) tree.setTextInputActive(true, textHints.get(target!))
  else queueMicrotask(stopTextInput)
}

// The native session stops at the end of the step that ended it, unless
// another one started by then: a blur and a focus in one handler are a move
// of the session. Sent at once, the stop would hide the on-screen keyboard on
// the platform's own time, and that hide would blur the newly focused node
// (window.ts, keyboardVisibility).
function stopTextInput(): void {
  if (!textInputActiveNow) tree.setTextInputActive(false)
}

/**
 * Moves keyboard focus to `nodeId`, or clears it with `null`. Fires `onBlur` on
 * the previously focused node and `onFocus` on the new one. No-op if the node
 * is already focused.
 *
 * Focus also scopes the text-entry session of a node with an `onTextInput`
 * handler: where starting one is invisible (no screen keyboard, or a physical
 * keyboard attached) it begins at focus; where it would raise an on-screen
 * keyboard it waits for an interaction - a tap on the focused node, or
 * startTextInput() - so focus alone never summons a keyboard. Focus moving
 * between text nodes carries an active session along; focus leaving them ends
 * it (and hides the keyboard).
 */
export function setFocus(nodeId: number | null): void {
  if (nodeId === focusedNodeId) return
  let oldId = focusedNodeId
  focusedNodeId = nodeId
  setFocusedNodeSignal(nodeId)
  if (oldId != null) {
    getEventHandler(oldId, "onBlur")?.()
  }
  if (nodeId != null) {
    getEventHandler(nodeId, "onFocus")?.()
  }
  syncTextInput(textInputEligible() && (textInputActiveNow || textInputInvisible()))
}

// Interactive trigger: pointer dispatch calls this when a tap lands on the
// focused node (window.ts), the moment a pending session may raise the
// on-screen keyboard.
export function activateTextInput(): void {
  if (textInputEligible()) syncTextInput(true)
}

/**
 * Begins text entry on the focused node: enables text-event delivery and, on
 * platforms that use one (and with no physical keyboard attached), raises the
 * on-screen keyboard. Focus alone never raises it; a tap on the focused node
 * triggers this automatically, so call it only for other interactions that
 * should (a remote's select on a focused field, a search button). Throws when
 * the focused node has no onTextInput handler.
 */
export function startTextInput(): void {
  if (!textInputEligible()) {
    throw new Error("startTextInput: no focused node with an onTextInput handler")
  }
  syncTextInput(true)
}


export interface BoundingBox {
  x: number
  y: number
  width: number
  height: number
}

/**
 * Returns the node's bounding box from the most recently computed layout,
 * relative to its nearest positioning context (an ancestor with an explicit
 * `position="relative"`, falling back to the window), or `null` if the node
 * has no layout or has not been laid out yet. This is a snapshot read, not
 * reactive: call it inside `onLayout` (or an event handler) to get values for
 * the current frame. Transforms anywhere in the chain (including the node's
 * own) compose fully; the box is the axis-aligned bounds of the transformed
 * quad. A detached node reports its painted box: its own w/h (or the
 * inherited box), or for `d-line` and `d-path` the geometry plus its stroke.
 * Under a perspective that puts part of the box behind the eye, the box is
 * the bounds of the part in front, cut at the eye's near plane (w of a
 * thousandth): a box reaching toward the eye projects that far out, up to
 * a thousand times its own size. That is the true projected geometry, not
 * clamped; the window shows what of it falls inside.
 */
export function getBoundingBox(node: { id: number }): BoundingBox | null {
  return tree.getBoundingBox(node.id)
}

/**
 * The rate this element's native motion runs at: its `timeScale`, else the
 * nearest declaring ancestor's, else 1 (0 is frozen). Multiply the step of
 * your own motion in the subtree (`onFrame` logic, a JS tween) by it, so
 * it pauses and slows with the transitions around it. `null` once the
 * element is gone. A snapshot read, not reactive: read it where you step.
 */
export function timeRate(node: { id: number }): number | null {
  return tree.timeRate(node.id)
}

/**
 * Like getBoundingBox, but always window-relative (getBoundingClientRect
 * semantics), the frame pointer event clientX/clientY are reported in.
 */
export function getBoundingBoxViewport(node: { id: number }): BoundingBox | null {
  return tree.getBoundingBoxViewport(node.id)
}

/**
 * The node's laid-out box in its parent's frame: layout output before any
 * transform composes (DOM offsetLeft/offsetTop/offsetWidth/offsetHeight
 * semantics). The untransformed companion to getBoundingBox: pointer events
 * report localX/localY in this box's units, whatever designSize fits or
 * transforms sit on the ancestor chain. A snapshot read like getBoundingBox
 * (call it inside `onLayout` or an event handler); `null` for detached nodes
 * and before the first layout.
 */
export function getLayoutBox(node: { id: number }): BoundingBox | null {
  return tree.getLayoutBox(node.id)
}

/**
 * The scroll offset a `<view>` is painted at now. While a `scrollX`/`scrollY`
 * transition runs this is the animated value, where the prop holds the
 * destination. A snapshot read like getLayoutBox, not reactive. The runtime
 * steps the transitions after the frame's callbacks, so in `onFrame`,
 * `onBeforeRender` and an event handler it is the last frame's value (what
 * the user sees), and in `onLayout` it is the value this frame paints.
 * `null` for a node that is gone or is not a view.
 */
export function getScrollOffset(node: { id: number }): ScrollOffset | null {
  return tree.getScrollOffset(node.id)
}

/**
 * Moves a view's scroll offset by a delta together with the motion it is in
 * (velocity and progress kept), and returns the new destination for the
 * scrollX/scrollY props to repeat; `null` for a node that is gone or is not a
 * view. The scroll primitive's own tool: an app shifts through
 * `Scroll.shiftBy`, which keeps the offset the props are written from.
 */
export function shiftScroll(node: { id: number }, dx: number, dy: number): ScrollOffset | null {
  return tree.shiftScroll(node.id, dx, dy)
}

/**
 * Has the node laid out again though nothing about it changed, which gives
 * the frame one more round of the post-layout handlers. The scroll
 * primitive's own tool, for a shift that comes after the round's measurement.
 */
export function requestLayout(node: { id: number }) {
  tree.requestLayout(node.id)
}

/**
 * Writes one axis of a view's scroll offset past its prop: for the scroll
 * primitive, when the prop holds the value already and the view does not.
 */
export function aimScroll(node: { id: number }, axis: "scrollX" | "scrollY", to: number) {
  tree.setProperty(node.id, axis, to)
}

/**
 * The texture id of a snapshot boundary's retained rasterization
 * (`repaintBoundary="snapshot"`): the subtree's pixels as a live texture any
 * GPU consumer - a `<texture>`, a shader or draw target binding, a 3d
 * material - samples by id. Allocated on the first call and stable for the
 * node's lifetime; the runtime re-points it at the current pixels after every
 * rasterization, which happens when the subtree or its box changes and when
 * its scale moves (past a ratio of 1.5, and once at rest), never because a
 * consumer animates (a static panel on an animated consumer costs no repaint). Empty until the first paint. Owned by
 * the boundary: `destroyTexture` throws on it, and unmounting the boundary
 * releases it. Throws if the node is not a snapshot boundary. Not a readback:
 * for pixels on the CPU use `captureSnapshot`.
 */
export function snapshotTexture(node: { id: number }): TextureId {
  return tree.snapshotTexture(node.id)
}

/**
 * Measures the rendered size of `text` in layout pixels under the given font
 * options (family, size, weight, style, maxLines), without adding it to the
 * tree. Useful for sizing or laying out around text before it is drawn.
 */
export function measureText(text: string, options?: tree.MeasureTextOptions): { width: number, height: number } {
  return tree.measureText(text, options)
}

/**
 * App-side line breaking. Segments `text` into wrap units (words with their
 * trailing whitespace) and shapes each in the given font, once, through the
 * shared word cache; laying lines out is then arithmetic over the units'
 * columns (`prepared.advance[i]`, `prepared.width[i]`, ...), with breakLines
 * for every line at one width, layoutNextLine for one line at a time, or a
 * loop of your own. This is how text goes into a shape, parts around an
 * obstacle that is not in the flow, pours across columns (layoutNextLine's
 * `cursor` continues a paragraph in the next box), fits a box by trying
 * sizes, and gets per-glyph positions (`carets: true`; the only kerned
 * source, see PreparedText.carets). Draw each line as a d-text of exactly
 * its own text. Re-breaking every frame is cheap - the words are shaped
 * already and the lines' d-texts hit the same cache - so a shape that moves
 * or breathes can re-flow at frame rate. A paragraph that just wraps in a
 * box is a <text>, which also does floats, balancing and ellipsis. A long
 * text's first prepare shapes every distinct word once (some 30 us a word
 * on a phone): prepare it per paragraph as the reader reaches it, or once
 * behind a drawn loading state, not on a frame that must animate.
 */
export function prepareText(text: string, options?: tree.MeasureTextOptions): tree.PreparedText {
  return tree.prepareText(text, options)
}

/**
 * Every line `prepared` breaks into at `width`, in one native call: the
 * <text> breaker itself, so the breaks are the ones a <text> of the same
 * words would make, and `textWrap` balances (up to `balanceMaxLines` lines)
 * or rescues a lone last word as a <text> does. The lines come back as
 * columns (`lines.from[i]`,
 * `lines.y[i]`, ...): line `i` holds units `from[i]` to `to[i]`, its text is
 * `prepared.text.slice(prepared.start[from[i]], prepared.end[to[i] - 1])`,
 * and `y` is its top, so a long text's visible lines are a binary search
 * over `y`. Infinity breaks at hard breaks only. For one line at a time (a
 * width per line, a cursor handed to the next box) use layoutNextLine;
 * both follow the same greedy rule.
 */
export function breakLines(prepared: tree.PreparedText, width: number, options?: tree.BreakLinesOptions): tree.TextLines {
  return tree.breakLines(prepared, width, options)
}

/**
 * Makes glyph cells ahead of their first use, off the frame: call it at
 * startup with the type scale the app draws in (the components' Window
 * does it for the theme's), so a screen's first paint in any of them never
 * waits for cells. Each entry names a font as a <text> would (line height
 * and maxLines are ignored) and warms its printable ASCII; an entry with a
 * `text` also warms the glyphs that string shapes to in the font (a
 * ligature, a curly quote, a letter beyond ASCII), so a headline or a
 * label the app knows it will draw is warm too. Anything else is made at
 * first use.
 */
export function warmText(entries: tree.WarmTextEntry[]): void {
  tree.warmText(entries)
}

/** One laid-out line from layoutNextLine. */
export type TextLine = {
  /** Unit range [from, to) into the prepared text's columns. */
  from: number
  to: number
  /** Character range into prepared.text: `text.slice(start, end)` is the line's text (break characters included). */
  start: number
  end: number
  /** Ink width: the units' advances plus the last unit's width, without its trailing whitespace. */
  width: number
  /** Highest ascent plus deepest descent on the line. */
  height: number
  ascent: number
  /** The line ended at a hard break rather than by running out of width. */
  hardBreak: boolean
  /** Where the next line starts; equal to `to`. */
  cursor: number
}

// Slack a line's width may be exceeded by and still fit, logical px: the
// width a laid-out box hands back is a float ulp off the width its text
// measured (the rendertree's layout::FIT_SLACK, the same value), so an
// exact fit wraps a word inside its own box. 1/64 px is a browser layout
// unit: far above any ulp drift, far below a visible overhang.
export const FIT_SLACK = 1 / 64

/**
 * Ink width of the wrap unit starting at unit `index`: its advance through
 * every glued piece that follows, plus the last piece's ink. What must fit on
 * the line for the unit to go on it.
 */
export function unitInk(prepared: tree.PreparedText, index: number): number {
  let { advance, width, glue, length } = prepared
  let ink = width[index]!
  let pen = 0
  for (let j = index + 1; j < length && glue[j]; j++) {
    pen += advance[j - 1]!
    ink = pen + width[j]!
  }
  return ink
}

/**
 * The next line of `prepared` from unit `cursor` that fits `width`, or null
 * when the text is used up. Greedy: units go on the line while the pen plus
 * the unit's ink stays within `width` (a hair of slack for float drift
 * included); a hard break ends the line; a unit
 * wider than `width` on its own goes on the line whole and overflows. Draw a
 * line as `<d-text anchorX="start" x y>{prepared.text.slice(line.start, line.end)}</d-text>`
 * with the same font options, which never wraps it again (a word that a caller
 * split can be a hair wider alone than in its place, by the kerning); its words
 * are already shaped, so that is cheap. With `runs`, a unit crossing a run boundary is several glued units
 * that always land on one line; draw such a line with a <span> per run.
 * Every line at one width, balanced if asked, is breakLines (one native
 * call, the same rule); floats and ellipsis are <text> features.
 */
export function layoutNextLine(prepared: tree.PreparedText, cursor: number, width: number): TextLine | null {
  let { length, advance, width: inks, ascent: ascents, descent: descents, hardBreak, glue } = prepared
  if (cursor >= length) return null
  let pen = 0
  let ascent = 0
  let descent = 0
  let i = cursor
  while (i < length) {
    // Glued pieces stay with the unit they continue: the whole wrap unit
    // (this piece through the last glued one) must fit for any of it to go on.
    // A unit with no piece glued to it is its own ink, the common case.
    if (i > cursor && !glue[i]) {
      let ink = i + 1 < length && glue[i + 1] ? unitInk(prepared, i) : inks[i]!
      if (pen + ink > width + FIT_SLACK) break
    }
    pen += advance[i]!
    if (ascents[i]! > ascent) ascent = ascents[i]!
    if (descents[i]! > descent) descent = descents[i]!
    i++
    if (hardBreak[i - 1]) break
  }
  let last = i - 1
  return {
    from: cursor,
    to: i,
    start: prepared.start[cursor]!,
    end: prepared.end[last]!,
    width: pen - advance[last]! + inks[last]!,
    height: ascent + descent,
    ascent,
    hardBreak: hardBreak[last] === 1,
    cursor: i,
  }
}