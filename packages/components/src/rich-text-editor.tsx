import { Show, createMemo, measureText, prepareText, untrack } from "@solidrt/core"
import type { TextBufferOptions } from "@solidrt/core/text-input"
import type { TextRunRange } from "flux:rendertree"
import { EditorField, fieldFontOf, sameFont, type EditKey } from "./editor-field"
import {
  createDocumentBuffer,
  type Attributes,
  type Document,
  type DocumentBuffer,
} from "./rich-text-document"
import type { EditorKeyboardProps, EditorLayoutProps, StyleProps, TransitionProps } from "./types"
import { theme } from "./theme"
import { policy } from "./policy"
import {
  backspacePatch,
  enterPatch,
  indentOf,
  listMarkers,
  listOf,
  tabPatch,
} from "./rich-text-lists"

export interface RichTextEditorProps extends TransitionProps, EditorKeyboardProps {
  value?: Document
  defaultValue?: Document
  onInput?: (value: Document) => void
  /**
   * Receives the editor's document buffer, the formatting API: `format`,
   * `formatBlock`, `insertAtom`, `attributes` (for toolbar state), plus the
   * text buffer's selection and edit methods. The app renders its own
   * controls around the editor and calls these.
   */
  editorRef?: (editor: DocumentBuffer) => void
  onFocus?: () => void
  onBlur?: () => void

  placeholder?: string
  disabled?: boolean
  autoFocus?: boolean
  /** Unconstrained (no `layout.height`, no flex sizing): rows to grow to before scrolling. Default unbounded. */
  maxRows?: number
  /**
   * While the user edits, Tab and Shift+Tab change the level of the selected
   * paragraphs when a list item is among them. Default true. False leaves
   * both keys to the focus navigation; indent with
   * `editor.formatBlock(indentBy(1))` instead.
   */
  tabIndents?: boolean

  ref?: (node: { id: number }) => void
  /** The box, plus the base font (`fontSize` etc., as on TextInput) the document's runs style from. */
  layout?: EditorLayoutProps
  style?: StyleProps
}

// The attributes the editor draws (anything else is carried in the document
// and ignored here). Inline: bold, italic, underline, code (mono), color,
// link (a URL string: primary color, underlined). Block: heading 1-3, list
// ("bullet", "ordered") and indent (levels, see rich-text-lists.ts).
// Font-affecting ones also feed the geometry (prepareText runs), so the
// caret and wrapping follow the drawn glyphs.
type Font = Pick<TextRunRange, "fontFamily" | "fontSize" | "fontStyle" | "fontWeight">

function fontOf(inline: Attributes, block: Attributes, base: number): Font {
  let font: Font = {}
  let heading = block.heading
  if (heading === 1) font.fontSize = theme.text.heading.size * policy.textScale
  else if (heading === 2) font.fontSize = theme.text.title.size * policy.textScale
  else if (heading === 3) font.fontSize = base
  if (heading === 1 || heading === 2 || heading === 3 || inline.bold) font.fontWeight = 700
  if (inline.italic) font.fontStyle = "italic"
  if (inline.code) font.fontFamily = theme.text.monoFamily
  return font
}

// One paragraph of a document: its text range (the "\n" included), its block
// attributes and its style intervals, the document runs cut at its ends.
type Interval = { start: number; end: number; inline: Attributes; block: Attributes }
type Paragraph = { start: number; block: Attributes; intervals: Interval[] }

function paragraphsOf(doc: Document): Paragraph[] {
  let out: Paragraph[] = []
  // In text order: the walk below visits each run once.
  let runs = doc.runs.toSorted((a, b) => a.start - b.start)
  let run = 0
  let covered = 0
  let start = 0
  while (true) {
    let newline = doc.text.indexOf("\n", start)
    let end = newline < 0 ? doc.text.length : newline + 1
    let block = doc.blocks[out.length] ?? {}
    let intervals: Interval[] = []
    // Runs are clamped to the text, and to what the runs before them leave
    // of it: a malformed document draws what it can.
    for (; run < runs.length; run++) {
      let r = runs[run]!
      let from = Math.max(r.start, start, covered)
      let to = Math.min(r.end, end)
      if (from < to) {
        intervals.push({ start: from, end: to, inline: r.attributes, block })
        covered = to
      }
      // A run that goes on belongs to the next paragraph too.
      if (r.end > end) break
    }
    out.push({ start, block, intervals })
    if (newline < 0) return out
    start = end
  }
}

// The piece of a line in one style.
type Span = { text: string; inline: Attributes; block: Attributes }

function sameSpans(a: Span[], b: Span[]): boolean {
  return (
    a.length === b.length &&
    a.every((s, i) => s.text === b[i]!.text && s.inline === b[i]!.inline && s.block === b[i]!.block)
  )
}

function sameRuns(a: TextRunRange[], b: TextRunRange[]): boolean {
  return (
    a.length === b.length &&
    a.every((r, i) => r.start === b[i]!.start && r.end === b[i]!.end && sameFont(r, b[i]!))
  )
}

// How far one level of a list or an indent goes, in em of the field's font:
// room for a marker of two digits.
const INDENT_STEP_EM = 2

// The space between a marker and its item's text, in em (Quill's).
const MARKER_GAP_EM = 0.3

// A drawn marker: its font where it differs from the field's, and the metrics
// that place it against the item's first line.
type Marker = { text: string; list: number; font: Font; width: number; ascent: number }

/**
 * Edits a rich text {@link Document} (styled runs, paragraph attributes,
 * inline atoms as U+FFFC) in the TextInput field: same focus, caret, keys,
 * wrapping and scrolling, always multiline. Formatting is driven through
 * `editorRef` (the document buffer), not a built-in toolbar. Atoms are drawn
 * as their placeholder character for now.
 */
export function RichTextEditor(props: RichTextEditorProps) {
  // The field's grapheme step, known once the field makes its layout; only
  // edits ask for it.
  let step: TextBufferOptions["step"]
  let editor = createDocumentBuffer({
    value: () => props.value,
    defaultValue: untrack(() => props.defaultValue),
    onInput: (d) => props.onInput?.(d),
    step: (text, offset, direction) => step!(text, offset, direction),
  })
  untrack(() => props.editorRef)?.(editor)

  // The field's font, which the fonts of the runs and the markers derive
  // from. A memo, equal by field: another `layout` with the same font (a field
  // that is resized) shapes and measures nothing again.
  let fieldFont = createMemo(() => fieldFontOf(props.layout), { equals: sameFont })
  let base = createMemo(() => fieldFont().fontSize!)
  let paragraphs = createMemo(() => paragraphsOf(editor.document()))

  // Geometry runs: every interval whose font differs from the base. A memo,
  // equal by value: the layout shapes the text again for another array, and an
  // indent or a color changes no font.
  let runs = createMemo(
    (): TextRunRange[] => {
      let size = base()
      let out: TextRunRange[] = []
      for (let { intervals } of paragraphs()) {
        for (let { start, end, inline, block } of intervals) {
          let font = fontOf(inline, block, size)
          if (Object.keys(font).length === 0) continue
          out.push({ start, end, ...font })
        }
      }
      return out
    },
    { equals: sameRuns },
  )

  // Only set props are passed: an explicit undefined would reach the tree.
  let spanProps = (i: Span): Record<string, unknown> => {
    let out: Record<string, unknown> = fontOf(i.inline, i.block, base())
    let link = typeof i.inline.link === "string"
    if (typeof i.inline.color === "string") out.color = i.inline.color
    else if (link) out.color = theme.color.primary
    if (i.inline.underline || link) out.textDecoration = "underline"
    return out
  }

  // The markers, in the font of their paragraph's block (an item that starts
  // with a bold word has a plain number).
  let markers = createMemo((): (Marker | null)[] => {
    let size = base()
    let metrics = new Map<string, { width: number; ascent: number }>()
    let field = fieldFont()
    let blocks = paragraphs().map((p) => p.block)
    return listMarkers(blocks).map((marker, i) => {
      if (!marker) return null
      let font = fontOf({}, blocks[i]!, size)
      let key = `${marker.text} ${font.fontSize} ${font.fontWeight}`
      let known = metrics.get(key)
      if (!known) {
        let options = { ...field, ...font }
        known = {
          width: measureText(marker.text, options).width,
          ascent: prepareText(marker.text, options).ascent[0]!,
        }
        metrics.set(key, known)
      }
      return { ...marker, font, ...known }
    })
  })

  let gap = () => MARKER_GAP_EM * base()

  // An item's text starts one step past its level, or further when a marker
  // of its list needs more room.
  let indents = createMemo((): number[] => {
    let step = INDENT_STEP_EM * base()
    let widest = new Map<number, number>()
    for (let m of markers()) if (m) widest.set(m.list, Math.max(widest.get(m.list) ?? 0, m.width))
    return markers().map((m, i) => {
      let level = indentOf(paragraphs()[i]!.block)
      return m ? Math.max((level + 1) * step, widest.get(m.list)! + gap()) : level * step
    })
  })

  // The paragraphs the selection touches, by their block attributes.
  let selectedBlocks = (): Attributes[] => {
    let { anchor, focus } = editor.selection()
    let start = Math.min(anchor, focus)
    let end = Math.max(anchor, focus)
    let all = paragraphs()
    return all
      .filter((p, i) => p.start <= end && (all[i + 1]?.start ?? Infinity) > start)
      .map((p) => p.block)
  }

  // Whether the caret, with nothing selected, is at the start of its
  // paragraph, and with `empty` whether the paragraph holds nothing too.
  let atParagraph = (options: { empty: boolean }): boolean => {
    let { anchor, focus } = editor.selection()
    let text = editor.value()
    if (anchor !== focus || (focus > 0 && text[focus - 1] !== "\n")) return false
    return !options.empty || focus === text.length || text[focus] === "\n"
  }

  // The keys that change a list instead of the text. The document buffer
  // knows nothing of them: a call through editorRef does what it says.
  let handleEditKey = (key: EditKey): boolean => {
    if (key === "Tab" || key === "Shift+Tab") {
      let blocks = selectedBlocks()
      let patch = props.tabIndents === false ? null : tabPatch(blocks, key === "Shift+Tab")
      if (!patch) return false
      // At the deepest level the key is still the list's, and changes nothing.
      if (blocks.some((b) => (patch(b).indent ?? 0) !== indentOf(b))) editor.formatBlock(patch)
      return true
    }
    if (!atParagraph({ empty: key === "Enter" })) return false
    let patch = (key === "Enter" ? enterPatch : backspacePatch)(editor.blockAttributes())
    if (patch) editor.formatBlock(patch)
    return patch !== null
  }

  return (
    <EditorField
      transition={props.transition}
      onTransitionEnd={props.onTransitionEnd}
      buffer={(s) => {
        step = s
        return editor
      }}
      runs={runs}
      indents={indents}
      lastLineFont={() => fontOf({}, paragraphs().at(-1)!.block, base())}
      blank={() =>
        editor.value().length === 0 && listOf(editor.document().blocks[0] ?? {}) === null
      }
      onEditKey={handleEditKey}
      renderLine={({ line, font, color }) => {
        let paragraph = () => paragraphs()[line().paragraph]
        // Per line, so that an edit draws the lines it changed and no other.
        let spans = createMemo(
          (): Span[] => {
            let { start, end, text } = line()
            return (paragraph()?.intervals ?? [])
              .filter((i) => i.end > start && i.start < end)
              .map((i) => ({
                text: text.slice(Math.max(i.start, start) - start, Math.min(i.end, end) - start),
                inline: i.inline,
                block: i.block,
              }))
          },
          { equals: sameSpans },
        )
        // On the first line of its item, right-aligned against the text and
        // on the line's baseline.
        let marker = () =>
          line().start === paragraph()?.start ? markers()[line().paragraph] : null
        return (
          <>
            <Show when={marker()}>
              {(m) => (
                <d-text
                  anchorX="end"
                  x={line().x - gap()}
                  y={line().y + line().ascent - m().ascent}
                  {...font()}
                  {...m().font}
                  color={color()}
                  maxLines={1}
                >
                  {m().text}
                </d-text>
              )}
            </Show>
            <d-text
              anchorX="start"
              x={line().x}
              y={line().y}
              {...font()}
              color={color()}
              maxLines={1}
            >
              {spans().map((s) => (
                <span {...spanProps(s)}>{s.text}</span>
              ))}
            </d-text>
          </>
        )
      }}
      onFocus={props.onFocus}
      onBlur={props.onBlur}
      placeholder={props.placeholder}
      disabled={props.disabled}
      autoFocus={props.autoFocus}
      multiline
      maxRows={props.maxRows}
      capitalize={props.capitalize}
      autocorrect={props.autocorrect}
      ref={props.ref}
      layout={props.layout}
      style={{ ...theme.components.richTextEditor, ...props.style }}
    />
  )
}
