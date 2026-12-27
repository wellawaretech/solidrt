// The editable field shared by TextInput and the rich text editor: a
// focusable box that edits a text buffer through the keyboard and text
// session, lays its lines out with core's createTextEditorLayout, keeps the
// caret in view and draws the caret; how a line's text is drawn and what the
// buffer holds are the caller's (renderLine, buffer). Internal to the
// package.
import {
  For,
  Show,
  arena,
  children,
  createEffect,
  createMemo,
  createSignal,
  onCleanup,
  focusedNode,
  getLayoutBox,
  getNodePath,
  onBack,
  onLayout,
  setFocus,
  startTextInput,
  textInputActive,
  untrack,
} from "@solidrt/core"
import { createTextEditorLayout } from "@solidrt/core/text-input"
import type { EditorLine, TextBuffer } from "@solidrt/core/text-input"
import type { Color, Gradient, KeyEvent, PointerEvent, TextInputHints } from "@solidrt/core"
import type { Element } from "solid-js"
import type { MeasureTextOptions, TextRunRange } from "flux:rendertree"
import { EditorSizer, fieldHeight } from "./editor-sizer"
import { registerNavAction } from "./focus-nav"
import { Text } from "./text"
import type { EditorKeyboardProps, EditorLayoutProps, StyleProps, TransitionProps } from "./types"
import { splitTextLayout, splitTransition, transitionEndFor, withTransitionDefaults } from "./types"
import { colorFade } from "./motion"
import { Surface } from "./surface"
import { theme } from "./theme"
import { policy } from "./policy"
import { space } from "./spacing"
import { PLAIN_RUN } from "./typography"

// Caret thickness. Shared so the drawn caret and the scroll offset's reserved
// edge column cannot drift apart.
const CARET_WIDTH = 1

// Caret blink half-period: how long the caret shows, then hides.
const CARET_BLINK_MS = 500

// An x past the end of any line, for the End key on a multiline field:
// offsetAtX answers the stop nearest to it, the line's last. Finite, because
// offsetAtX compares distances, and every distance to Infinity is Infinity.
const END_OF_LINE_X = 1e9

// What a hidden field draws for each character: BULLET, as browsers do, and
// in every bundled font.
const HIDDEN_CHARACTER = "\u2022"

/** What a text field is for: the keyboard it asks for, and whether it hides its text. */
export type TextInputType = NonNullable<TextInputHints["type"]>

// The types whose text is a secret: drawn hidden, unless revealed.
const SECRET_TYPES: readonly TextInputType[] = ["password", "pin"]

// The types a keyboard must not correct: the platform's default is on for
// every one of them.
const EXACT_TYPES: readonly TextInputType[] = ["email", "username", ...SECRET_TYPES]

// The keyboard settings of a field's text sessions, from its props.
export function keyboardHints(
  props: EditorKeyboardProps & { type?: TextInputType; multiline?: boolean },
): TextInputHints {
  let exact = props.type != null && EXACT_TYPES.includes(props.type)
  return {
    type: props.type,
    capitalize: props.capitalize,
    autocorrect: props.autocorrect ?? (exact ? false : undefined),
    multiline: props.multiline ? true : undefined,
  }
}

/** What the shell hands renderLine for one laid-out line. */
export type LineRender = {
  line: () => EditorLine
  /** The field's resolved font (family, size, line height, style, weight), the base for the line's text. */
  font: () => MeasureTextOptions
  /** The field's text color. */
  color: () => Color | Gradient
}

export type EditKey = "Enter" | "Backspace" | "Tab" | "Shift+Tab"

export interface EditorFieldProps extends TransitionProps, EditorKeyboardProps {
  /**
   * Creates the buffer the field edits, given the grapheme `step` from the
   * field's geometry (createTextEditorLayout.step); called once.
   */
  buffer: (
    step: (text: string, offset: number, direction: "left" | "right") => number,
  ) => TextBuffer
  /** Styled ranges over the text for the geometry (prepareText `runs`). */
  runs?: () => TextRunRange[] | undefined
  /** The left offset of each paragraph, px (createTextEditorLayout's `indents`). */
  indents?: () => readonly number[]
  /** What the blank last line's font changes from the field's. */
  lastLineFont?: () => MeasureTextOptions
  /** Whether the field holds nothing, so that the placeholder may show. Default: it has no text. */
  blank?: () => boolean
  /**
   * A key that may mean something else to this field's content, before the
   * field acts on it: true when the caller used it. Enter comes from a
   * multiline field's key and from an on-screen keyboard's "\n", not from a
   * paste. An unused Tab goes on, to the focus navigation.
   */
  onEditKey?: (key: EditKey) => boolean
  /** Draws one line: detached content at the line's x and y inside the viewport. */
  renderLine: (r: LineRender) => Element

  onSubmit?: (value: string) => void
  /** The user backed out of the field (Escape, or the platform's back): fires, then the field blurs. The value is left as it is. */
  onCancel?: () => void
  onFocus?: () => void
  onBlur?: () => void
  placeholder?: string
  disabled?: boolean
  autoFocus?: boolean
  multiline?: boolean
  maxRows?: number
  type?: TextInputType
  /** Shows the text of a secret type (see SECRET_TYPES). */
  revealed?: boolean
  /** Drawn at the end of the field, inside its border. */
  endContent?: Element
  ref?: (node: { id: number }) => void
  /** The box, plus the font the text is shaped in (theme body font by default; fontSize is scaled by policy.textScale). */
  layout?: EditorLayoutProps
  style?: StyleProps
}

// Font options compared field by field: the same keys with the same values.
export function sameFont(a: MeasureTextOptions, b: MeasureTextOptions): boolean {
  let ka = Object.keys(a) as (keyof MeasureTextOptions)[]
  let kb = Object.keys(b) as (keyof MeasureTextOptions)[]
  return ka.length === kb.length && ka.every((k) => a[k] === b[k])
}

// The font a field with this layout shapes its text in: the layout's font
// fields over the theme's body role, resolved like Text resolves its own
// (family, scaled size, line height, style, weight).
export function fieldFontOf(layout: EditorLayoutProps | undefined): MeasureTextOptions {
  return {
    fontFamily: layout?.fontFamily ?? theme.text.fontFamily,
    fontSize: (layout?.fontSize ?? theme.text.body.size) * policy.textScale,
    lineHeight: layout?.lineHeight ?? theme.text.body.lineHeight,
    ...PLAIN_RUN,
    fontStyle: layout?.fontStyle ?? PLAIN_RUN.fontStyle,
    fontWeight: layout?.fontWeight ?? theme.text.body.weight,
  }
}

// The caret moves through the text (Left/Right/Home/End, Up/Down by line when
// multiline), edits happen at the caret, and the inner box scrolls to keep it
// in view. Printable text arrives via onTextInput (post-IME commit).
// onKeyDown handles caret movement, Backspace/Delete, Enter/select, Escape -
// and stops those keys from bubbling further. Focused and editing are
// distinct (see activateField): navigation focuses, select begins editing,
// Enter while editing submits (single-line) or inserts a newline
// (multiline). A tap puts the caret at the nearest position. Range selection:
// Shift+movement (and Shift+tap) extends from the anchor, a mouse/pen drag
// selects (stealing the gesture arena on its first move), Ctrl/Cmd+A selects
// all; the highlight draws behind the lines while focused, and edits on a
// range replace it (the buffer's own behavior). Ctrl/Cmd+C/X/V go through
// navigator.clipboard (copy and cut need a range, and text that is not
// hidden; single-line paste flattens line breaks). A tap outside the field blurs it (core's outside-tap blur in
// window.ts). Escape and the user's back (core's onBack stack: the Android
// button, the pad's back) cancel: onCancel fires, then the field blurs.
export function EditorField(props: EditorFieldProps) {
  let [caretOn, setCaretOn] = createSignal(true)

  let node: { id: number } | undefined
  let column: { id: number } | undefined
  let viewport: { id: number } | undefined
  let end: { id: number } | undefined
  let blinkId: any = null

  // The caret shows solid for a full half-period after any activity (the
  // session starting, a move, an edit, a tap) and blinks from there: the
  // timer restarts on each, as editors do, so the caret never vanishes under
  // a typing hand and a read right after an input finds it drawn. A
  // wall-clock interval on purpose: it wakes twice a second, where an onFrame
  // loop would hold a standing frame request for every editing field. Timers
  // follow the dev clock control (pause, step), so a frozen frame keeps the
  // caret it had.
  let startBlink = () => {
    setCaretOn(true)
    if (blinkId != null) clearInterval(blinkId)
    blinkId = setInterval(() => setCaretOn((v) => !v), CARET_BLINK_MS)
  }
  // Activity before the session (a tap's own pointerdown precedes it, and a
  // navigation-focused field takes Home and End with no session yet) or after
  // it ended (a paste that settles late) has no blink to restart; the
  // editing effect below starts it.
  let restartBlink = () => {
    if (blinkId != null) startBlink()
  }

  // Derived from core's reactive focus (setFocus is the only writer); the
  // onFocus/onBlur handlers below keep only the caller callbacks.
  // focusedNode() is read FIRST, unconditionally: the memo may first compute
  // before the ref has set `node`, and short-circuiting past the read would
  // leave it dependency-free, frozen false forever.
  let focused = createMemo(() => {
    let id = focusedNode()
    return id != null && id === node?.id
  })

  // Focused and editing are distinct (see activateField): a field focused by
  // navigation, or by autoFocus/setFocus on a device whose on-screen keyboard
  // would come up, has no text session until a tap or startTextInput(), and
  // typing does nothing. The caret means "you can type", so it follows the
  // session, not focus: a focused-not-editing field shows only its focus
  // ring. Where the session starts invisibly at focus (desktop, physical
  // keyboard) the two coincide.
  let editing = createMemo(() => focused() && textInputActive())

  // The blink runs exactly while editing. An effect rather than the focus
  // handler: setFocus fires onFocus before it starts the session, so even
  // on desktop the handler runs with textInputActive() still false.
  createEffect(
    () => editing(),
    (active) => {
      if (!active) return
      startBlink()
      return () => {
        if (blinkId != null) clearInterval(blinkId)
        blinkId = null
      }
    },
  )

  // Grapheme steps from the editor's caret stops; the editor is created
  // below and only consulted from event handlers, after both exist. The
  // factory is a one-shot by contract: read once, deliberately untracked.
  let buffer = untrack(() => props.buffer)((_text, offset, direction) =>
    editor.step(offset, direction),
  )
  let value = buffer.value

  // Whether the field hides its text now. A hidden text is one line of dots,
  // with nothing in it to break at, so the combination is a mistake.
  let secret = (): boolean => {
    let type = props.type
    if (type == null || !SECRET_TYPES.includes(type)) return false
    if (props.multiline)
      throw new TypeError(`TextInput: type "${type}" does not work with multiline`)
    return true
  }
  let hidden = (): boolean => secret() && !props.revealed
  // Read once here so that a field made with the mistake throws from its own
  // component, as one error, and not from each computation that reads it.
  untrack(secret)

  // The selection's text, for copy/cut.
  let selectedText = (): string => {
    let { anchor, focus } = buffer.selection()
    return value().slice(Math.min(anchor, focus), Math.max(anchor, focus))
  }

  // autoFocus runs in an effect, not the ref: setFocus fires onFocus and reads
  // the node's onTextInput handler to toggle the keyboard, and those handlers
  // are only registered after the element's props are applied. The ref can fire
  // before that, so focusing there would no-op.
  createEffect(
    () => props.autoFocus,
    (autoFocus) => {
      if (autoFocus && node) setFocus(node.id)
    },
  )

  // A press on the end content is that content's own: it reaches the field on
  // its way up (and goes on to an enclosing scroller), but takes no focus.
  // Its own handler below keeps core from the rest: the blur of another
  // field, and the keyboard of this one. A text there is only a label of the
  // field, and a press on it is one on the field.
  let onEndContent = (e: PointerEvent): boolean =>
    !endIsText() && end !== undefined && getNodePath(e.target).includes(end.id)

  // The field's local point, less where the viewport stands in the field, plus
  // its scroll is a content point; the nearest caret stop on the line under it.
  // The point is the field's and not the viewport's, so that a press on the
  // padding, where a finger that aims at the start of a line lands, finds the
  // nearest stop too. Locals are exact even on the frozen down path, so a drag
  // keeps mapping after the pointer leaves the field. Null when no point of the
  // field is under the pointer (behind the eye of a perspective, under a scale
  // of 0): the caret stays.
  let offsetAt = (e: PointerEvent): number | null => {
    let outer = column && getLayoutBox(column)
    let inner = viewport && getLayoutBox(viewport)
    if (e.localX === null || e.localY === null || !outer || !inner) return null
    let line = editor.lineAtY(e.localY - outer.y - inner.y + editor.scrollY())
    return editor.offsetAtX(line, e.localX - outer.x - inner.x + editor.scrollX())
  }

  // Drag-select: a mouse/pen down on the field arms the pointer, and its
  // first move steals the gesture arena - precise pointers select text over
  // an enclosing scroller's pan, as desktop editors do. Touch never arms, so
  // a finger drag still scrolls (touch range selection is a later,
  // handle-based interaction); Shift+tap extends everywhere.
  let dragArmed: number | null = null
  let dragActive: number | null = null
  let dragOwner = {
    cancel: () => {
      dragActive = null
    },
  }

  // Tap-to-position: the offset under the tap takes the caret (Shift keeps
  // the anchor to extend), before the focus starts the text session.
  let handlePointerDown = (e: PointerEvent) => {
    if (props.disabled || onEndContent(e)) return
    let offset = offsetAt(e)
    if (offset !== null) {
      buffer.setSelection(e.shiftKey ? buffer.selection().anchor : offset, offset)
      if (e.pointerType !== "touch" && (e.button == null || e.button === 0)) dragArmed = e.pointerId
      restartBlink()
    }
    if (node) setFocus(node.id)
  }

  let handlePointerMove = (e: PointerEvent) => {
    if (props.disabled) return
    if (dragArmed === e.pointerId) {
      dragArmed = null
      if (arena.steal(e.pointerId, dragOwner)) dragActive = e.pointerId
    }
    if (dragActive === e.pointerId) {
      let offset = offsetAt(e)
      if (offset === null) return
      buffer.setSelection(buffer.selection().anchor, offset)
      restartBlink()
    }
  }

  // A lift or a cancel: the selection drag ends where it is.
  let handlePointerEnd = (e: PointerEvent) => {
    if (dragArmed === e.pointerId) dragArmed = null
    if (dragActive === e.pointerId) {
      arena.release(e.pointerId, dragOwner)
      dragActive = null
    }
  }

  // The caller's handlers are read untracked: setFocus runs the focus and
  // blur handlers synchronously, and a caller focusing from an effect (this
  // field's own autoFocus, an app's setFocus) would otherwise land these
  // prop reads inside its owned scope, where dev warns STRICT_READ_UNTRACKED.
  // A handler is a one-shot read by nature; nothing here re-runs on a
  // handler swap, and the swapped-in one is read at the next event.
  let handleFocus = () => {
    untrack(() => props.onFocus)?.()
  }

  let handleBlur = () => {
    untrack(() => props.onBlur)?.()
  }

  // Keys the input consumes stop propagating: an ancestor (or an app-global
  // shortcut on the window) must not also act on an ArrowLeft that moved the
  // caret. Anything else (e.g. ctrl+s) bubbles on, and so does a key of a
  // control in the end content. The key's target says so, not the focus now:
  // that control's handler can have moved the focus back to the field.
  let handleKeyDown = (e: KeyEvent) => {
    if (props.disabled || e.target !== node?.id) return
    let consumed = true
    if (e.key === "Backspace") {
      if (!props.onEditKey?.("Backspace")) buffer.deleteBackward()
      restartBlink()
    } else if (e.key === "Delete") {
      buffer.deleteForward()
      restartBlink()
    } else if (e.key.startsWith("Arrow") && !textInputActive()) {
      // Focused but not editing: no caret shows, and the keys are a remote's
      // way on to the next control (the end content's button, say).
      consumed = false
    } else if (e.key === "ArrowLeft") {
      buffer.move("left", { extend: e.shiftKey })
      restartBlink()
    } else if (e.key === "ArrowRight") {
      buffer.move("right", { extend: e.shiftKey })
      restartBlink()
    } else if (e.key === "Home" || e.key === "End") {
      // Multiline: the current line's ends (offsetAtX at 0 / far right, so a
      // wrap boundary resolves to the position that shows on this line).
      if (props.multiline) {
        let offset = editor.offsetAtX(editor.caretLine(), e.key === "Home" ? 0 : END_OF_LINE_X)
        buffer.setSelection(e.shiftKey ? buffer.selection().anchor : offset, offset)
      } else {
        buffer.move(e.key === "Home" ? "start" : "end", { extend: e.shiftKey })
      }
      restartBlink()
    } else if (props.multiline && (e.key === "ArrowUp" || e.key === "ArrowDown")) {
      moveLine(e.key === "ArrowUp" ? -1 : 1, e.shiftKey)
      restartBlink()
    } else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "a") {
      buffer.setSelection(0, value().length)
      restartBlink()
    } else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "c") {
      // Copy acts only on a range; an empty selection leaves the key (and the
      // clipboard) alone and lets it bubble to app shortcuts.
      let text = selectedText()
      if (text.length === 0) consumed = false
      else if (!hidden())
        navigator.clipboard
          .writeText(text)
          .catch((err) => console.warn("Clipboard copy failed: " + err))
    } else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "x") {
      let text = selectedText()
      if (text.length === 0) consumed = false
      else if (!hidden()) {
        // The range deletes immediately, as native editors cut; a failed
        // clipboard write is reported, not undone.
        navigator.clipboard
          .writeText(text)
          .catch((err) => console.warn("Clipboard cut failed: " + err))
        buffer.insertText("")
        restartBlink()
      }
    } else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "v") {
      navigator.clipboard.readText().then(
        (text) => {
          if (text.length === 0) return
          if (!props.multiline) text = text.replace(/\r?\n/g, " ")
          buffer.insertText(text)
          restartBlink()
        },
        (err) => console.warn("Clipboard paste failed: " + err),
      )
    } else if (e.key === "Tab" && textInputActive() && !e.ctrlKey && !e.metaKey && !e.altKey) {
      consumed = props.onEditKey?.(e.shiftKey ? "Shift+Tab" : "Tab") ?? false
      if (consumed) restartBlink()
    } else if (props.multiline && e.key === "Enter" && textInputActive()) {
      if (!props.onEditKey?.("Enter")) buffer.insertText("\n")
      restartBlink()
    } else if (e.key === "Enter" || e.code === "Select") {
      // The remote center key's `key` is "Unidentified"; match its code.
      activateField()
    } else if (e.key === "Escape") {
      cancel()
    } else if (e.key.length === 1 && !e.ctrlKey && !e.metaKey && textInputActive()) {
      // A printable key is this field's text (it arrives as a text-input
      // event); consumed here so a typed Space never reaches the window as
      // the focus navigation's select.
    } else {
      consumed = false
    }
    if (consumed) e.stopPropagation()
  }

  let handleTextInput = (e: any) => {
    if (props.disabled) return
    let text = e.text ?? ""
    if (!(text === "\n" && props.onEditKey?.("Enter"))) buffer.insertText(text)
    restartBlink()
  }

  // Up/Down: the offset on the neighbouring line nearest the caret's x; on
  // the first/last line they go to the text's start/end, as editors do.
  // `extend` (Shift held) keeps the anchor to grow a selection.
  let moveLine = (delta: number, extend: boolean) => {
    let target = editor.caretLine() + delta
    let count = editor.lines().length
    let offset =
      target < 0 ? 0 : target >= count ? value().length : editor.offsetAtX(target, editor.caret().x)
    buffer.setSelection(extend ? buffer.selection().anchor : offset, offset)
  }

  // Select on the focused field: focused and editing are distinct states. A
  // field reached by navigation is focused but has no text session yet -
  // select begins one (raising the on-screen keyboard where used, e.g. a TV
  // with no keyboard attached); while editing, it submits (a multiline field
  // has no submit: Enter inserts a newline and select is left to bubble to
  // the caller). On platforms where the session starts invisibly at focus
  // (desktop, physical keyboard) the first branch never runs and Enter
  // submits as always. Registered as the nav action too, for a controller's
  // south button.
  let activateField = () => {
    if (props.disabled) return
    if (!textInputActive()) {
      startTextInput()
    } else if (!props.multiline) {
      props.onSubmit?.(value())
      setFocus(null)
    }
  }

  // Cancel mirrors submit: the callback, then the blur. Escape reaches it
  // through the key handler (the focused field consumes the key, so a window
  // shortcut on Escape never fires on the same press); the user's back
  // through the back stack, where the field is a step while focused. Focus
  // comes after any enclosing overlay mounted, so the field tops the stack
  // and a back leaves the field before it closes the overlay.
  let cancel = () => {
    props.onCancel?.()
    setFocus(null)
  }

  createEffect(
    () => focused(),
    (isFocused) => {
      if (!isFocused) return
      return onBack((e) => {
        e.preventDefault()
        cancel()
      })
    },
  )

  let unregisterNav: (() => void) | null = null

  onCleanup(() => {
    unregisterNav?.()
    // An unmount mid-drag must not leave a resolved arena claim behind.
    if (dragActive != null) arena.release(dragActive, dragOwner)
  })

  // Style overrides fall back to theme defaults. The border doubles as the
  // focus ring (ring color at the focus width) while focused, when the
  // focus-ring policy asks for a visible indicator.
  let textColor = () => props.style?.color ?? theme.color.text
  let surfaceColor = () => props.style?.backgroundColor ?? theme.color.surface
  let ring = () => focused() && policy.focusRing
  let borderColor = () =>
    props.style?.borderColor ?? (ring() ? theme.color.ring : theme.color.border)
  let borderWidth = () =>
    props.style?.borderWidth ?? (ring() ? theme.borderWidth.focus : theme.borderWidth.sm)
  let borderRadius = () => props.style?.borderRadius ?? theme.radius.md

  let blank = () => (props.blank ? props.blank() : value().length === 0)
  let showPlaceholder = () => !focused() && blank() && (props.placeholder ?? "").length > 0
  let showCaret = () => editing() && caretOn() && !showPlaceholder()

  // Everything inside the viewport is detached: the value is drawn per
  // laid-out line by renderLine (createTextEditorLayout breaks the lines from
  // the prepared text, at the viewport width when multiline) and the caret is
  // a d-rect at the measured before-caret width on its line, so typing, caret
  // movement, blink and scroll never touch layout. The single-line viewport
  // carries an explicit height (detached content takes no layout slot) equal
  // to the one-line height; a multiline viewport stretches to the field's
  // height. The editor layout keeps the caret in view (its offsets land in the
  // post-layout flush, before paint); scrollX/scrollY are paint-time
  // translates that also apply to detached children.
  // Every metric - the rows, the caret, the scroll math, the placeholder -
  // derives from the font, so a field at a larger size grows as one. The box
  // half of the layout is what the view takes.
  let layout = createMemo(() => splitTextLayout(props.layout))
  // A memo, equal by field: the editor layout reads the font on every
  // caret, text or size change, and rebuilding it (theme and policy) per
  // read cost more than the geometry it fed.
  let font = createMemo(() => fieldFontOf(props.layout), { equals: sameFont })
  let fontSize = () => font().fontSize!
  let rowHeight = () => Math.round(fontSize() * font().lineHeight!)
  let editor = createTextEditorLayout(
    () => viewport,
    () => ({
      text: value(),
      font: font(),
      runs: props.runs?.(),
      mask: hidden() ? HIDDEN_CHARACTER : undefined,
      indents: props.indents?.(),
      lastLineFont: props.lastLineFont && { ...font(), ...props.lastLineFont() },
      caret: buffer.caret(),
      // Constant, not tied to caret visibility: the caret's footprint does not
      // change as it blinks, so reserving the column only when shown would swing
      // the scroll offset every blink and shift text that exactly fills the box.
      caretWidth: CARET_WIDTH,
      wrap: props.multiline ?? false,
    }),
  )
  let caret = editor.caret

  // Whether a layout has given the viewport a width, from which the editor
  // layout wraps the text. After that one's own handler, so both take effect
  // in the same flush.
  let [laidOut, setLaidOut] = createSignal(false)
  let stopWaiting = onLayout(() => {
    let box = viewport && getLayoutBox(viewport)
    if (!box || box.width === 0) return
    setLaidOut(true)
    stopWaiting()
  })
  // Until then a field that wraps holds an EditorSizer instead of its lines,
  // and is as tall as that.
  let sizing = () => props.multiline === true && !laidOut()

  // The viewport's natural height: one row single-line; multiline, the
  // content's height, at least one row and at most maxRows rows. It is the
  // viewport's flex basis in the field's column, not a fixed size: a
  // multiline viewport grows and shrinks with the field's box (flexGrow and
  // flexShrink below), so a field the caller sizes - `layout.height`,
  // `flexGrow: 1` in a sized parent, a parent too small for the content -
  // is a fixed box that scrolls to the caret, and an unconstrained one
  // grows with its content. Both the field and the viewport take minHeight
  // 0 for that: a flex item's automatic minimum is its content height,
  // which would pin the content-sized basis and overflow the parent
  // instead of shrinking (CSS needs the same `min-height: 0`). Single-line
  // never flexes: it is one row, centered in a taller box.
  let maxHeight = () => (props.maxRows != null ? props.maxRows * rowHeight() : undefined)
  let viewportHeight = (): number | undefined => {
    if (!props.multiline) return rowHeight()
    if (sizing()) return undefined
    let last = editor.lines().at(-1)!
    return Math.max(
      rowHeight(),
      Math.min(fieldHeight(last.y + last.height), maxHeight() ?? Infinity),
    )
  }

  let split = () => splitTransition(props.transition)

  // Resolved once via children(): the test for content and the mount site
  // must share one build (see Button).
  let endContent = children(() => props.endContent)
  // False too, so that `endContent={value() && <Clear />}` draws no empty box.
  let hasEndContent = () => endContent() != null && endContent() !== false && endContent() !== ""
  let endIsText = () => typeof endContent() === "string" || typeof endContent() === "number"

  return (
    <view
      transition={split().root}
      onTransitionEnd={transitionEndFor("root", props.onTransitionEnd)}
      ref={(n: { id: number }) => {
        node = n
        unregisterNav?.()
        unregisterNav = registerNavAction(n.id, activateField)
        // A ref callback runs in the element's owned scope, so the caller's
        // ref is read untracked (see handleFocus).
        untrack(() => props.ref)?.(n)
      }}
      textInputHints={keyboardHints(props)}
      focusable
      cursor="text"
      flexDirection="row"
      alignItems="center"
      minHeight={props.multiline ? 0 : undefined}
      paddingLeft={space("md")}
      paddingRight={space("md")}
      paddingTop={space("md")}
      paddingBottom={space("md")}
      {...layout().box}
      x={props.style?.x}
      y={props.style?.y}
      scale={props.style?.scale}
      rotate={props.style?.rotate}
      opacity={props.style?.opacity}
      onPointerDown={handlePointerDown}
      onPointerMove={handlePointerMove}
      onPointerUp={handlePointerEnd}
      onPointerCancel={handlePointerEnd}
      onFocus={handleFocus}
      onBlur={handleBlur}
      onKeyDown={handleKeyDown}
      onTextInput={handleTextInput}
    >
      <Surface
        role="control"
        fill={surfaceColor()}
        radius={borderRadius()}
        material={props.style?.material}
        glow={props.style?.glow}
        sunken
        outline={{ color: borderColor(), width: borderWidth() }}
        fillTransition={split().background}
        onFillTransitionEnd={transitionEndFor("background", props.onTransitionEnd)}
        outlineTransition={split().border}
        onOutlineTransitionEnd={transitionEndFor("border", props.onTransitionEnd)}
      />
      <view
        ref={(n: { id: number }) => (column = n)}
        flexDirection="column"
        // Where the row sits in a field taller than it, as the layout says.
        justifyContent={layout().box.justifyContent ?? "center"}
        alignSelf="stretch"
        flexGrow={1}
        flexBasis={0}
        minWidth={0}
        minHeight={props.multiline ? 0 : undefined}
      >
        <view
          ref={(n: { id: number }) => (viewport = n)}
          height={viewportHeight()}
          minHeight={props.multiline ? 0 : undefined}
          flexGrow={props.multiline ? 1 : 0}
          flexShrink={props.multiline ? 1 : 0}
          alignSelf="stretch"
          overflow="hidden"
          scrollX={editor.scrollX()}
          scrollY={editor.scrollY()}
        >
          {sizing() ? (
            <EditorSizer
              text={value()}
              lines={editor.lines()}
              runs={props.runs?.() ?? []}
              font={font()}
              lastLineFont={props.lastLineFont?.()}
              caretWidth={CARET_WIDTH}
              minHeight={rowHeight()}
              maxHeight={maxHeight()}
            />
          ) : showPlaceholder() ? (
            // Start-anchored: the placeholder shapes at its natural width, one
            // line that never wraps, and the viewport clips it; its box is
            // the text's own. It starts where the text will.
            <d-text
              anchorX="start"
              x={editor.lines()[0]!.x}
              {...font()}
              color={theme.color.textMuted}
              maxLines={1}
            >
              {props.placeholder ?? ""}
            </d-text>
          ) : (
            <>
              {focused() ? (
                <For
                  each={editor.selectionRects(buffer.selection().anchor, buffer.selection().focus)}
                  keyed={false}
                >
                  {(r) => (
                    <d-rect
                      color={theme.color.selection}
                      x={r().x}
                      y={r().y}
                      w={r().width}
                      h={r().height}
                    />
                  )}
                </For>
              ) : null}
              <For each={editor.lines()} keyed={false}>
                {(line) => props.renderLine({ line, font, color: textColor })}
              </For>
              {showCaret() ? (
                <d-rect
                  color={textColor()}
                  x={caret().x}
                  y={caret().y + (caret().height - fontSize()) / 2}
                  w={CARET_WIDTH}
                  h={fontSize()}
                />
              ) : null}
            </>
          )}
        </view>
      </view>
      <Show when={hasEndContent()}>
        <view
          ref={(n: { id: number }) => (end = n)}
          onPointerDown={(e: PointerEvent) => {
            if (!endIsText()) e.preventDefault()
          }}
          cursor={endIsText() ? undefined : "default"}
          marginLeft={space("sm")}
          flexShrink={0}
          alignSelf={props.multiline ? "flex-end" : "center"}
        >
          {endIsText() ? <Text muted>{endContent()}</Text> : endContent()}
        </view>
      </Show>
    </view>
  )
}
