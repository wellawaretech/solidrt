// Headless text-input mechanism. These primitives own the objective parts of
// an editable field -- the value buffer (text + caret/selection) and the line
// and caret geometry with the scroll that keeps the caret in view -- and
// nothing with a UI opinion. Caret blink, keybindings, placeholder and styling
// are policy and belong to the component (the "skin") that composes these.

import { createMemo, createSignal, flush, latest, untrack } from "@solidjs/signals"
import { FIT_SLACK, getLayoutBox, layoutNextLine, measureText, prepareText, unitInk } from "./core"
import type { MeasureTextOptions, PreparedText, TextRunRange } from "flux:rendertree"
import { onLayout } from "./window"

/**
 * A text selection as anchor/focus character offsets, following the same model
 * as the platform editors (Flutter's TextSelection, the DOM Selection): the
 * anchor is where the selection started, the focus is the moving end where the
 * caret sits. A collapsed selection (anchor === focus) is a plain caret.
 */
export type Selection = { anchor: number; focus: number }

export type MoveDirection = "left" | "right" | "start" | "end"

export type TextBufferOptions = {
  /**
   * Controlled value accessor. When it returns a string, the buffer mirrors it
   * and edits flow out only through onInput (the internal text is bypassed).
   * The selection is always buffer-owned editing state regardless.
   */
  value?: () => string | undefined
  /** Initial value when uncontrolled. */
  defaultValue?: string
  /** Called with the new text after every edit, already clamped to maxLength. */
  onInput?: (value: string) => void
  /** Max length in UTF-16 code units, as `string.length`; inserts past it are cut, between characters. */
  maxLength?: () => number | undefined
  /**
   * The offset one caret step left/right of `offset` in `text`: what a
   * single Left/Right, Backspace or Delete moves over. Defaults to one code
   * unit, which splits surrogate pairs and combining marks; an editor with
   * grapheme geometry (createTextEditorLayout.step) supplies the real one.
   */
  step?: (text: string, offset: number, direction: "left" | "right") => number
  /**
   * Called before every edit with the range it replaces and the text going
   * in (already clamped to maxLength), for owners that keep parallel state
   * over the text (a rich text document's attributed runs). setValue/clear
   * report a whole-text replace.
   */
  onReplace?: (start: number, end: number, text: string) => void
}

export type TextBuffer = {
  /** Current text: the controlled value if provided, else internal state. */
  value(): string
  /** Current selection, clamped to the text length. Collapsed = a caret. */
  selection(): Selection
  /** The focus offset (where the caret sits). */
  caret(): number
  /** Replace the current selection with text, then collapse the caret after it. */
  insertText(text: string): void
  /** Delete the selection if any, else the character before the caret. */
  deleteBackward(): void
  /** Delete the selection if any, else the character after the caret. */
  deleteForward(): void
  /** Move the caret. `extend` keeps the anchor to grow a selection (else collapses). */
  move(direction: MoveDirection, options?: { extend?: boolean }): void
  /** Set the selection directly (offsets are clamped to the text length). */
  setSelection(anchor: number, focus: number): void
  /** Replace the whole value, caret to the end. */
  setValue(next: string): void
  /** Clear to empty. */
  clear(): void
}

/**
 * An editable text buffer that bridges controlled/uncontrolled use and owns the
 * caret/selection. With a `value` accessor the buffer is controlled: edits do
 * not mutate internal text, they only call `onInput` so the owner can update its
 * source. Without one it holds the text itself. The selection is always
 * buffer-owned state and is clamped to the current text length on read, so an
 * external truncation of a controlled value cannot leave the caret dangling.
 * Every edit is clamped to `maxLength`. Consecutive edits in one task observe
 * each other - required for burst input, where several handlers run with no
 * microtask between them. The text and the selection are the latest ones, also
 * while asynchronous work (a query that runs again for the edit) holds the
 * writes back from the rest of the app: a field shows what is typed at once.
 */
export function createTextBuffer(options: TextBufferOptions = {}): TextBuffer {
  let initial = options.defaultValue ?? ""
  let [internalValue, setInternalValue] = createSignal(initial)

  // Read through `latest`, as the selection is: a write that shares its batch
  // with one that asynchronous work depends on is held until that work lands,
  // and a plain read gives the text from before it. The next key of a burst
  // would edit that one, and drop the character between.
  let value = () => latest(() => options.value?.() ?? internalValue())
  let controlled = () => latest(() => options.value?.()) != null

  // The caret starts at the end of the current text: for a controlled buffer
  // that is the owner's value, which defaultValue does not reflect. A
  // one-shot read by design, so untracked (the buffer is created in a
  // component body, where a bare reactive read is flagged).
  let initialCaret = untrack(value).length
  let [selectionState, setSelectionState] = createSignal<Selection>({
    anchor: initialCaret,
    focus: initialCaret,
  })

  let selection = (): Selection => {
    let len = value().length
    let s = latest(selectionState)
    return { anchor: Math.min(s.anchor, len), focus: Math.min(s.focus, len) }
  }

  // Ordered selection bounds [start, end).
  let range = (): [number, number] => {
    let { anchor, focus } = selection()
    return anchor <= focus ? [anchor, focus] : [focus, anchor]
  }

  let setCaret = (offset: number) => setSelectionState({ anchor: offset, focus: offset })

  let step = (text: string, offset: number, direction: "left" | "right"): number => {
    if (options.step)
      return Math.max(0, Math.min(options.step(text, offset, direction), text.length))
    return direction === "left" ? Math.max(0, offset - 1) : Math.min(text.length, offset + 1)
  }

  // Every edit is a replace of [start, end) by `text`, caret after it. The
  // inserted text is clamped to what maxLength leaves room for. The flush
  // runs the writes (including a controlled owner's from onInput) before
  // returning, and `latest` reads them, held back or not: edits must observe
  // each other within one task, because event bursts can dispatch several
  // handlers with no microtask between them (Android IME input arrives as
  // backspace+commit bursts; see okf/done/event-burst-stale-signal-reads.md).
  let replace = (start: number, end: number, text: string) => {
    let v = value()
    let max = options.maxLength?.()
    if (max != null) text = clampText(text, Math.max(0, max - (v.length - (end - start))))
    options.onReplace?.(start, end, text)
    let next = v.slice(0, start) + text + v.slice(end)
    if (!controlled()) setInternalValue(next)
    setCaret(start + text.length)
    options.onInput?.(next)
    flush()
  }

  return {
    value,
    selection,
    caret: () => selection().focus,

    insertText: (text) => {
      let [start, end] = range()
      replace(start, end, text)
    },

    deleteBackward: () => {
      let [start, end] = range()
      if (start !== end) replace(start, end, "")
      else if (start > 0) replace(step(value(), start, "left"), start, "")
    },

    deleteForward: () => {
      let v = value()
      let [start, end] = range()
      if (start !== end) replace(start, end, "")
      else if (end < v.length) replace(end, step(v, end, "right"), "")
    },

    move: (direction, opts) => {
      let extend = opts?.extend ?? false
      let { anchor, focus } = selection()
      let len = value().length
      // A non-extending left/right on a range collapses to the near edge.
      if (!extend && anchor !== focus && (direction === "left" || direction === "right")) {
        setCaret(direction === "left" ? Math.min(anchor, focus) : Math.max(anchor, focus))
        flush()
        return
      }
      let next = focus
      if (direction === "left") next = step(value(), focus, "left")
      else if (direction === "right") next = step(value(), focus, "right")
      else if (direction === "start") next = 0
      else if (direction === "end") next = len
      setSelectionState({ anchor: extend ? anchor : next, focus: next })
      flush()
    },

    setSelection: (anchor, focus) => {
      let len = value().length
      setSelectionState({ anchor: Math.min(anchor, len), focus: Math.min(focus, len) })
      flush()
    },

    setValue: (next) => replace(0, value().length, next),
    clear: () => replace(0, value().length, ""),
  }
}

export type TextEditorLayoutInput = {
  text: string
  font: MeasureTextOptions
  /**
   * Styled ranges over `text` (prepareText `runs`): the geometry then follows
   * per-run fonts. The text is shaped again for another array, so hand out the
   * same one while the ranges are the same (a memo).
   */
  runs?: TextRunRange[]
  /**
   * One character to draw in place of each grapheme of `text`, a line break
   * included, for a field that hides what it holds: the lines then carry the
   * masked text (EditorLine.text) and its geometry, in the base font (`runs`
   * do not apply). Every offset in and out stays an offset into `text`, so
   * the buffer needs no knowledge of the mask, and the caret and the
   * selection keep their place when it comes or goes.
   */
  mask?: string
  /** Caret offset into `text`. */
  caret: number
  /** Px reserved so the caret stays visible at the viewport edge. Default 0. */
  caretWidth?: number
  /** Break lines at the viewport width; else one line per hard break. */
  wrap: boolean
  /**
   * The left offset of each paragraph, px: its lines start there and wrap at
   * what is left of the viewport width. A paragraph ends at a "\n" (another
   * hard break, such as U+2028, is a new line of the same paragraph); one
   * with no entry has no offset. Not clamped to the viewport.
   */
  indents?: readonly number[]
  /** The font of the blank last line (an empty text, or one ending in a hard break), which no run can cover. Default `font`. */
  lastLineFont?: MeasureTextOptions
}

/** One drawn line of an editor: `text` at `x`, `y`, `height` tall, for the offsets `start` to `end` of the input's text. */
export type EditorLine = {
  start: number
  end: number
  /** What the line draws: the input's `text.slice(start, end)`, or the mask once per grapheme of it. */
  text: string
  /** Where the line starts: its paragraph's indent. */
  x: number
  y: number
  height: number
  /** From `y` to the baseline. */
  ascent: number
  /** Ink width, from `x`. */
  width: number
  /** Index of the paragraph the line is part of (see TextEditorLayoutInput.indents). */
  paragraph: number
}

/** The caret's box in content coordinates (before scroll). */
export type CaretRect = { x: number; y: number; height: number }

/** One line's slice of a selection highlight, in content coordinates (before scroll). */
export type SelectionRect = { x: number; y: number; width: number; height: number }

export type TextEditorLayout = {
  lines(): EditorLine[]
  caret(): CaretRect
  /** Index into lines() of the line the caret sits on. */
  caretLine(): number
  /** The caret position (grapheme boundary) on line `line` nearest to content x. */
  offsetAtX(line: number, x: number): number
  /** Highlight boxes for the anchor..focus range, one per touched line; empty when collapsed. */
  selectionRects(anchor: number, focus: number): SelectionRect[]
  /** Index of the line at content y (clamped to the first/last line). */
  lineAtY(y: number): number
  /** The caret position one grapheme left/right of `offset`; a break sequence is one step. For createTextBuffer's `step`. */
  step(offset: number, direction: "left" | "right"): number
  scrollX(): number
  scrollY(): number
}

/**
 * The line and caret geometry of an editable text, plus the scroll offsets
 * that keep the caret within the viewport node. Lines come from prepareText
 * (with caret stops) + layoutNextLine at the viewport width (or unbounded
 * when not wrapping) and are drawn by the caller, one d-text per line. A unit
 * wider than the wrap width is split into its graphemes first, so long
 * unbroken text wraps instead of overflowing. An empty text, or one ending in
 * a hard break, still gets a (blank) last line to sit the caret on. Caret
 * positions are the units' grapheme stops: the caret x, the nearest position
 * to an x, and a caret step all come from the same shaping that is drawn.
 * With `indents` each paragraph wraps at what its indent leaves of the width
 * and its lines start there; every x in and out counts from the content's
 * left edge, the indent included.
 *
 * The scroll offsets are retained between frames and only adjusted when the
 * caret would fall outside the visible range, so stationary text does not
 * jump. They derive from the caret, the lines and the viewport size, so a
 * frame that changes none of them does no scroll work. The viewport size is
 * the node's layout box (the untransformed solved box: the lines are drawn in
 * the node's own frame, so an ancestor's scale must not change the wrap
 * width), read in onLayout; the post-layout flush drains the update before
 * paint, so lines and scroll track a caret, text or size change in the same
 * frame. Until a layout gives the viewport a width the text is placed
 * unwrapped, a line per hard break, and the lines are not yet as tall as they
 * are going to be. An editor that grows with its text must not take its
 * height from them in that first layout: a scroller around it would cut its
 * offset to the short content. Let the viewport hold the text itself in that
 * layout, in the flow and undrawn, and put the lines in its place from an
 * `onLayout` handler once `getLayoutBox` gives the viewport a width; they are
 * then there before the paint. The first height is the one of the lines when
 * that text wraps as they do and gives the viewport no width of its own: a
 * `<view opacity={0} width={0} minWidth="100%" paddingRight={caretWidth}>`
 * with a `<text>` in the same font, its `runs` as `<span>`s, a `<text>` with a
 * `marginLeft` for each change of indent, and a space at the end of a text
 * that is empty or ends in a hard break. A size change that re-breaks
 * nothing (an empty field, lines that still fit, a height-only change) stops
 * at the line placement: the lines,
 * the caret and everything the caller derives from them keep their values
 * and re-run nothing, and the placement reads the break inputs through a
 * memo of its own rather than `input()` (which a caller builds per read),
 * so a field inside a resizing box costs one placement of its units per
 * frame, not a flush of its whole graph. Pure geometry: no caret rendering
 * and no placeholder/visual policy.
 */
export function createTextEditorLayout(
  viewport: () => { id: number } | undefined,
  input: () => TextEditorLayoutInput,
): TextEditorLayout {
  // Width and height apart: wrapping depends on the width alone, so a
  // height-only change (a field growing with its content) re-breaks nothing.
  // The width is null until a layout gives the node one: the text is then placed
  // unwrapped. Wrapped at a width of 0 it would be a line per grapheme, all of
  // them mounted by the caller and dropped again in the same frame.
  let [viewportWidth, setViewportWidth] = createSignal<number | null>(null)
  let [viewportHeight, setViewportHeight] = createSignal(0)

  // The font as a value: input() builds a fresh options object per read, so
  // field equality is what lets the metrics below key on the font itself.
  let font = createMemo(() => input().font, { equals: sameOptions })

  // The width of one space, the selection's break sliver, and the metrics of
  // the synthesized blank line. Measured once per font, not once per
  // placement.
  let breakWidth = createMemo(() => measureText(" ", font()).width)
  let lastLineFont = createMemo(() => input().lastLineFont ?? font(), { equals: sameOptions })
  let blankLine = createMemo(() => ({
    height: measureText(" ", lastLineFont()).height,
    ascent: prepareText(" ", lastLineFont()).ascent[0]!,
  }))

  // What the shaping depends on, apart from the rest of the input: a caret
  // that moves must not prepare the text again. `runs` counts as changed when
  // it is another array, so a caller keeps the array while its styles hold.
  let shaping = createMemo(
    (): ShapeInput => {
      let { text, runs, mask } = input()
      return { text, runs, mask }
    },
    { equals: (a, b) => a.text === b.text && a.runs === b.runs && a.mask === b.mask },
  )
  let shown = createMemo((): ShownText => {
    let { text, runs, mask } = shaping()
    if (mask != null) return maskText(text, mask, font())
    return {
      units: prepareText(text, { ...font(), runs, carets: true }),
      slice: (start, end) => text.slice(start, end),
    }
  })
  let prepared = () => shown().units

  // What the breaks depend on, apart from the rest of the input: the caller
  // builds input() per read (a field's value, font, caret and runs - some
  // twenty reactive reads), and a placement re-run for a viewport width
  // change must not pay for that. Equal by field, so only a real change
  // reaches the placement.
  let breaking = createMemo(
    (): BreakInput => {
      let { text, wrap, caretWidth = 0, indents = NO_INDENTS } = input()
      return { text, wrap, caretWidth, indents }
    },
    { equals: sameBreakInput },
  )

  // Lines carry their unit range so the caret math walks only their units.
  // Equal placements (same units, same breaks and metrics) keep the previous
  // value, so nothing downstream re-runs for a width change that changed
  // no line. Within a changed placement, a line equal to its predecessor
  // keeps the previous object: a row bound to it (a non-keyed <For> item)
  // sees no change and writes nothing, so a moved break costs the lines it
  // touched, not every line of the field.
  type PlacedLine = EditorLine & { from: number; to: number; hardBreak: boolean }
  // `holds` is the range of wrap widths [min, max) the breaker yields these
  // same lines at (see holdRange); the layout handler skips a width inside it.
  type Placement = { units: PreparedText; lines: PlacedLine[]; holds: [number, number] }
  let placed = createMemo(
    (prev): Placement => {
      let { text, wrap, caretWidth, indents } = breaking()
      // Wrapped lines leave room for the caret at the end of a full line, so a
      // wrapping editor never scrolls horizontally.
      let measured = wrap ? viewportWidth() : null
      let room = (paragraph: number): number =>
        measured === null
          ? Infinity
          : Math.max(0, measured - caretWidth - (indents[paragraph] ?? 0))
      let units = measured === null ? prepared() : splitWide(prepared(), text, shown().slice, room)
      let out: PlacedLine[] = []
      let y = 0
      let paragraph = 0
      let line = layoutNextLine(units, 0, room(paragraph))
      let hardBreak = false
      while (line) {
        out.push({
          start: line.start,
          end: line.end,
          text: shown().slice(line.start, line.end),
          x: indents[paragraph] ?? 0,
          y,
          height: line.height,
          ascent: line.ascent,
          width: line.width,
          paragraph,
          from: line.from,
          to: line.to,
          hardBreak: line.hardBreak,
        })
        y += line.height
        hardBreak = line.hardBreak
        if (hardBreak && endsParagraph(text, line.end)) paragraph++
        line = layoutNextLine(units, line.cursor, room(paragraph))
      }
      if (out.length === 0 || hardBreak) {
        let n = units.length
        let end = text.length
        out.push({
          start: end,
          end,
          text: "",
          x: indents[paragraph] ?? 0,
          y,
          ...blankLine(),
          width: 0,
          paragraph,
          from: n,
          to: n,
          hardBreak: false,
        })
      }
      if (prev && prev.units === units) {
        for (let i = 0; i < out.length && i < prev.lines.length; i++) {
          if (sameLine(prev.lines[i]!, out[i]!)) out[i] = prev.lines[i]!
        }
      }
      // Split units are the width's own (a unit wider than it), so those
      // lines hold for no other width.
      let holds: [number, number] =
        units === prepared() ? holdRange(units, out) : [Infinity, Infinity]
      return { units, lines: out, holds }
    },
    { equals: samePlacement },
  )
  let lines = createMemo((): EditorLine[] => placed().lines)

  // The caret stops of a line, left to right, with the pen advanced per unit;
  // duplicates at unit seams (a unit's end is the next one's start) skipped.
  let lineStops = (index: number): { offset: number; x: number }[] => {
    let { units, lines } = placed()
    let line = lines[index]
    if (!line) return []
    let stops: { offset: number; x: number }[] = []
    let { first, offset, x } = units.carets!
    let pen = line.x
    for (let u = line.from; u < line.to; u++) {
      for (let k = first[u]!; k < first[u + 1]!; k++) {
        if (stops.length && stops[stops.length - 1]!.offset === offset[k]) continue
        stops.push({ offset: offset[k]!, x: pen + x[k]! })
      }
      pen += units.advance[u]!
    }
    if (stops.length === 0) stops.push({ offset: line.start, x: line.x })
    return stops
  }

  // The line an offset sits on: the first whose range extends past it, so an
  // offset on a soft-wrap boundary is the start of the next line (one offset
  // is one position; a caret does not hang after the wrap space, which would
  // take an affinity flag). The very end of the text is on the last line.
  let lineOf = (offset: number): number => {
    let ls = lines()
    for (let i = 0; i < ls.length; i++) {
      if (offset < ls[i]!.end) return i
    }
    return ls.length - 1
  }
  let caretLine = createMemo(() => lineOf(input().caret))

  // The x of the last stop at or before `offset` on line `index` (an offset
  // inside a grapheme, e.g. from a controlled value, snaps back).
  let xAt = (index: number, offset: number): number => {
    let x = lines()[index]?.x ?? 0
    for (let stop of lineStops(index)) {
      if (stop.offset > offset) break
      x = stop.x
    }
    return x
  }

  let caret = createMemo((): CaretRect => {
    let offset = input().caret
    let index = caretLine()
    let line = lines()[index]!
    return { x: xAt(index, offset), y: line.y, height: line.height }
  })

  // Only positions that show on this line are candidates: a boundary offset
  // that displays on the next line is that line's start, not this one's end.
  let offsetAtX = (index: number, x: number): number => {
    let best = lines()[index]?.start ?? 0
    let bestDistance = Infinity
    for (let stop of lineStops(index)) {
      if (lineOf(stop.offset) !== index) continue
      let d = Math.abs(stop.x - x)
      if (d < bestDistance) {
        best = stop.offset
        bestDistance = d
      }
    }
    return best
  }

  // One box per line the range touches, offsets snapped to stops like the
  // caret. A line the selection continues past (every one but the last)
  // highlights to its ink end plus a space width, so the selected break - a
  // newline, or the wrap the range crosses - is visible, and a selected empty
  // line shows as that sliver alone. The last line ends at the focus stop; a
  // range ending on a wrap boundary owns a zero-width box there (the boundary
  // offset displays on the next line) and drops it.
  let selectionRects = (anchor: number, focus: number): SelectionRect[] => {
    let start = Math.min(anchor, focus)
    let end = Math.max(anchor, focus)
    if (start >= end) return []
    let ls = lines()
    let first = lineOf(start)
    let last = lineOf(end)
    let out: SelectionRect[] = []
    for (let i = first; i <= last; i++) {
      let line = ls[i]!
      let x = i === first ? xAt(i, start) : line.x
      let width = i === last ? xAt(i, end) - x : Math.max(line.x + line.width - x, 0) + breakWidth()
      if (width <= 0) continue
      out.push({ x, y: line.y, width, height: line.height })
    }
    return out
  }

  let lineAtY = (y: number): number => {
    let ls = lines()
    let index = 0
    while (index + 1 < ls.length && ls[index + 1]!.y <= y) index++
    return index
  }

  let step = (offset: number, direction: "left" | "right"): number => {
    let { units } = placed()
    let { start, end, length } = units
    let stops = units.carets!
    let text = input().text
    if (direction === "right") {
      for (let u = 0; u < length; u++) {
        if (end[u]! <= offset) continue
        for (let k = stops.first[u]!; k < stops.first[u + 1]!; k++)
          if (stops.offset[k]! > offset) return stops.offset[k]!
        // Past the unit's shaped text: over its break characters in one step.
        return end[u]!
      }
      return text.length
    }
    for (let u = length - 1; u >= 0; u--) {
      if (start[u]! >= offset) continue
      for (let k = stops.first[u + 1]! - 1; k >= stops.first[u]!; k--)
        if (stops.offset[k]! < offset) return stops.offset[k]!
      return start[u]!
    }
    return 0
  }

  // Each offset follows from its own previous value: `follow` moves it only
  // when the caret has left the visible range, so the memo carries the
  // retained position across recomputes.
  let scrollX = createMemo((prev: number | undefined): number => {
    let { caretWidth, wrap } = breaking()
    if (wrap) return 0
    let contentWidth = lines().reduce((w, l) => Math.max(w, l.x + l.width), 0)
    let c = caret()
    return follow(prev ?? 0, c.x, caretWidth, viewportWidth() ?? 0, contentWidth + caretWidth)
  })
  let scrollY = createMemo((prev: number | undefined): number => {
    let ls = lines()
    let last = ls[ls.length - 1]!
    let c = caret()
    return follow(prev ?? 0, c.y, c.height, viewportHeight(), last.y + last.height)
  })

  // Whether the lines placed at the last written width are what the breaker
  // yields at `width` too. Such a width is not written: the write would mark
  // the whole graph below the placement for a re-check that finds nothing,
  // which is what a field inside a resizing box paid per frame. So
  // viewportWidth lags the box by less than a break while wrapping, and a
  // placement re-run for a text change at the lagging width is checked here
  // again on that frame and corrected before paint (writes from onLayout
  // land in the same frame's re-layout; the same holds for the height
  // below). Unwrapped, the width is the horizontal scroll's extent and is
  // always written.
  let keepsBreaks = (width: number): boolean => {
    let { wrap, caretWidth } = breaking()
    if (!wrap) return false
    let [min, max] = placed().holds
    let w = Math.max(0, width - caretWidth)
    return w >= min && w < max
  }

  // The same for the height: a height at which the retained scroll offset
  // still keeps the caret in view is not written, so the scroll graph stays
  // untouched while a short field's box grows and shrinks.
  let keepsScroll = (height: number): boolean => {
    let ls = lines()
    let last = ls[ls.length - 1]!
    let c = caret()
    let current = scrollY()
    return follow(current, c.y, c.height, height, last.y + last.height) === current
  }

  onLayout(() => {
    let node = viewport()
    // A node with no box, or one of no width (a collapsed pane), shows no
    // text: the lines keep the last width, or none.
    let box = node && getLayoutBox(node)
    if (!box) return
    let breaks = box.width > 0 && (viewportWidth() === null || !keepsBreaks(box.width))
    if (breaks) setViewportWidth(box.width)
    // The lines that keepsScroll reads are the ones before a new width, so
    // with one the height is always written.
    if (breaks || !keepsScroll(box.height)) setViewportHeight(box.height)
  })

  return { lines, caret, caretLine, offsetAtX, selectionRects, lineAtY, step, scrollX, scrollY }
}

// What an editor lays out and draws: the prepared units, whose offsets are
// into the input's text, and the drawn text between two such offsets.
type ShownText = { units: PreparedText; slice: (start: number, end: number) => string }

// The offsets of `text` between graphemes, its start and end included: the
// shaper's caret stops, and the unit ends, since a line break is one step past
// its unit's stops.
function graphemeBounds(text: string, font?: MeasureTextOptions): number[] {
  let units = prepareText(text, { ...font, carets: true })
  let { first, offset } = units.carets!
  let bounds = [0]
  let bound = (at: number) => {
    if (at > bounds[bounds.length - 1]!) bounds.push(at)
  }
  for (let u = 0; u < units.length; u++) {
    for (let k = first[u]!; k < first[u + 1]!; k++) bound(offset[k]!)
    bound(units.end[u]!)
  }
  return bounds
}

// The code units of one code point at most: a surrogate pair.
const CODE_POINT_UNITS = 2

// The start of `text` that fits `max` code units, cut between graphemes: a
// cut inside one leaves another character, or half of a surrogate pair, which
// is no text at all. Whether a grapheme ends at `max` depends on what comes
// before it and the one code point after it, so only that much is measured: a
// long paste costs no more than the field holds. That slice can itself end in
// half a pair, hence toWellFormed, which keeps every offset.
function clampText(text: string, max: number): string {
  if (text.length <= max) return text
  let bounds = graphemeBounds(text.slice(0, max + CODE_POINT_UNITS).toWellFormed())
  return text.slice(0, bounds.findLast((at) => at <= max) ?? 0)
}

// `text` drawn as one `mask` per grapheme. The units are the mask
// characters', shaped as one text of their own, with their offsets rewritten
// to the grapheme boundaries of `text`. The geometry
// is then the mask's and the offsets are the text's, which is all that the
// lines, the caret, the selection and the steps read.
function maskText(text: string, mask: string, font: MeasureTextOptions): ShownText {
  if (mask.length !== 1)
    throw new TypeError(
      `createTextEditorLayout: mask must be one character, not ${JSON.stringify(mask)}`,
    )
  let bounds = graphemeBounds(text, font)
  let units = prepareText(mask.repeat(bounds.length - 1), { ...font, carets: true })
  let toText = (at: number) => bounds[at]!
  let carets = units.carets!
  return {
    units: {
      ...units,
      text,
      start: units.start.map(toText),
      end: units.end.map(toText),
      carets: { ...carets, offset: carets.offset.map(toText) },
    },
    slice: (start, end) =>
      mask.repeat(bounds.reduce((n, at) => (at > start && at <= end ? n + 1 : n), 0)),
  }
}

// Whether the hard break that ends at `end` ends a paragraph too: only "\n"
// does (see TextEditorLayoutInput.indents).
const NEWLINE = 10
function endsParagraph(text: string, end: number): boolean {
  return text.charCodeAt(end - 1) === NEWLINE
}

// A grapheme that is white space, by the property the text engine asks.
const WHITE_SPACE = /^\p{White_Space}+$/u

// Wrap units wider than the `room` of their paragraph (through their glued
// pieces) split into one unit per grapheme (from their caret stops), so the
// greedy breaker wraps them as `<text>`'s overflowWrap "anywhere" does. A break
// can come between any two graphemes, a run's end included; white space stays
// in the unit of the grapheme before it in its piece, and out of its ink, so it
// hangs past the end of the line. `drawn` is what the units show of the text
// between two offsets, which under a mask is not the text itself. One thing is
// not as in `<text>`: that shapes each grapheme alone, and here they keep the
// advances they have in the word, kerned, as the line that is drawn has them.
// Everything else is passed through as is; with nothing to split, the
// prepared text itself.
function splitWide(
  prepared: PreparedText,
  text: string,
  drawn: (start: number, end: number) => string,
  room: (paragraph: number) => number,
): PreparedText {
  let n = prepared.length
  let { start, end, advance, width: ink, ascent, descent, hardBreak, glue, run } = prepared
  // Units are visited in order, each once per pass.
  let paragraph = 0
  let width = room(paragraph)
  let fits = (u: number) => glue[u] || unitInk(prepared, u) <= width + FIT_SLACK
  let pass = (u: number) => {
    if (hardBreak[u] && endsParagraph(text, end[u]!)) width = room(++paragraph)
  }
  let u0 = 0
  while (u0 < n && fits(u0)) pass(u0++)
  if (u0 === n) return prepared
  paragraph = 0
  width = room(paragraph)
  let carets = prepared.carets!
  let out = {
    start: [] as number[],
    end: [] as number[],
    advance: [] as number[],
    width: [] as number[],
    ascent: [] as number[],
    descent: [] as number[],
    hardBreak: [] as number[],
    glue: [] as number[],
    run: [] as number[],
    first: [] as number[],
    offset: [] as number[],
    x: [] as number[],
  }
  // One unit out: its range and metrics, with source unit `u`'s ascent,
  // descent and run.
  let push = (
    u: number,
    from: number,
    to: number,
    pieceAdvance: number,
    pieceInk: number,
    hard: number,
    glued: number,
  ) => {
    out.start.push(from)
    out.end.push(to)
    out.advance.push(pieceAdvance)
    out.width.push(pieceInk)
    out.ascent.push(ascent[u]!)
    out.descent.push(descent[u]!)
    out.hardBreak.push(hard)
    out.glue.push(glued)
    if (run) out.run.push(run[u]!)
    out.first.push(out.offset.length)
  }
  let wide = false
  for (let u = 0; u < n; u++) {
    if (!glue[u]) wide = !fits(u)
    pass(u)
    let k0 = carets.first[u]!
    let k1 = carets.first[u + 1]!
    if (!wide || k1 - k0 <= 2) {
      push(u, start[u]!, end[u]!, advance[u]!, ink[u]!, hardBreak[u]!, wide ? 0 : glue[u]!)
      for (let k = k0; k < k1; k++) {
        out.offset.push(carets.offset[k]!)
        out.x.push(carets.x[k]!)
      }
      continue
    }
    let white = (k: number) => WHITE_SPACE.test(drawn(carets.offset[k]!, carets.offset[k + 1]!))
    // Each grapheme lies between two stops, `from` and the next one; `to` is
    // the stop after the white space that follows it.
    for (let from = k0, to = k0; from + 1 < k1; from = to) {
      to = from + 1
      while (to + 1 < k1 && white(to)) to++
      let last = to === k1 - 1
      let x = carets.x[from]!
      push(
        u,
        carets.offset[from]!,
        last ? end[u]! : carets.offset[to]!,
        (last ? advance[u]! : carets.x[to]!) - x,
        white(from) ? 0 : Math.max(0, Math.min(carets.x[from + 1]!, ink[u]!) - x),
        last ? hardBreak[u]! : 0,
        0,
      )
      for (let k = from; k <= to; k++) {
        out.offset.push(carets.offset[k]!)
        out.x.push(carets.x[k]! - x)
      }
    }
  }
  out.first.push(out.offset.length)
  return {
    text: prepared.text,
    length: out.start.length,
    start: Uint32Array.from(out.start),
    end: Uint32Array.from(out.end),
    advance: Float32Array.from(out.advance),
    width: Float32Array.from(out.width),
    ascent: Float32Array.from(out.ascent),
    descent: Float32Array.from(out.descent),
    hardBreak: Uint8Array.from(out.hardBreak),
    glue: Uint8Array.from(out.glue),
    run: run ? Int32Array.from(out.run) : undefined,
    carets: {
      first: Uint32Array.from(out.first),
      offset: Uint32Array.from(out.offset),
      x: Float32Array.from(out.x),
    },
  }
}

// The wrap widths [min, max) at which the greedy breaker yields exactly
// `lines` over `units`: every line's ink fits (min), and no line's first
// unit fits at the end of the line before it (max), except across a hard
// break, where it never joins. Greedy breaking is decided line by line on
// just those two tests, so inside the range the placement is unchanged. Both
// are widths of the viewport, so a line's own indent counts.
function holdRange(
  units: PreparedText,
  lines: { from: number; to: number; x: number; width: number; hardBreak: boolean }[],
): [number, number] {
  let min = 0
  let max = Infinity
  for (let i = 0; i < lines.length; i++) {
    let line = lines[i]!
    if (line.x + line.width > min) min = line.x + line.width
    let next = lines[i + 1]
    if (!next || line.hardBreak || next.from >= units.length) continue
    let pen = line.x
    for (let u = line.from; u < line.to; u++) pen += units.advance[u]!
    let join = pen + unitInk(units, next.from)
    if (join < max) max = join
  }
  return [min, max]
}

const NO_INDENTS: readonly number[] = []

type ShapeInput = Pick<TextEditorLayoutInput, "text" | "runs" | "mask">
type BreakInput = { text: string; wrap: boolean; caretWidth: number; indents: readonly number[] }

function sameBreakInput(a: BreakInput, b: BreakInput): boolean {
  return (
    a.text === b.text &&
    a.wrap === b.wrap &&
    a.caretWidth === b.caretWidth &&
    sameNumbers(a.indents, b.indents)
  )
}

function sameNumbers(a: readonly number[], b: readonly number[]): boolean {
  return a === b || (a.length === b.length && a.every((n, i) => n === b[i]))
}

// Font options compared field by field: the same keys with the same values.
function sameOptions(a: MeasureTextOptions, b: MeasureTextOptions): boolean {
  let ka = Object.keys(a) as (keyof MeasureTextOptions)[]
  let kb = Object.keys(b) as (keyof MeasureTextOptions)[]
  return ka.length === kb.length && ka.every((k) => a[k] === b[k])
}

// The same break (text range) at the same place with the same metrics. Only
// for lines of the same units, where the range decides the drawn text too.
function sameLine(a: EditorLine, b: EditorLine): boolean {
  return (
    a.start === b.start &&
    a.end === b.end &&
    a.x === b.x &&
    a.y === b.y &&
    a.height === b.height &&
    a.ascent === b.ascent &&
    a.width === b.width &&
    a.paragraph === b.paragraph
  )
}

// Two placements of the same units with the same lines, break for break and
// metric for metric.
function samePlacement(
  a: { units: PreparedText; lines: EditorLine[] },
  b: { units: PreparedText; lines: EditorLine[] },
): boolean {
  if (a.units !== b.units || a.lines.length !== b.lines.length) return false
  return a.lines.every((l, i) => sameLine(l, b.lines[i]!))
}

// The scroll offset along one axis that keeps [pos, pos + size] within a
// viewport of `extent`, moved only when it is out of view and clamped to the
// content.
function follow(
  current: number,
  pos: number,
  size: number,
  extent: number,
  content: number,
): number {
  if (extent <= 0) return 0
  let next = current
  if (pos < current) next = pos
  else if (pos + size > current + extent) next = pos + size - extent
  return Math.max(0, Math.min(next, Math.max(0, content - extent)))
}
