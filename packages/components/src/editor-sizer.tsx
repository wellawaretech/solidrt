// What a field that wraps holds until its first layout: its text in the flow,
// not drawn. The field places its lines itself, at a width that only a layout
// gives, and this gives that layout pass the height the lines are going to
// have. A height the field would have to guess is wrong for everything that
// reads the pass: a scroller cuts its offset to it, a list stores it as the
// size of a row, a sibling shares the rest of the column. The text wraps here
// as the lines do, but for a word wider than its line: the flow measures its
// letters apart and the field as they stand in the word, kerned, so a break in
// it can come a letter earlier. Internal to the package.
import { For, createMemo } from "@solidrt/core"
import type { EditorLine } from "@solidrt/core/text-input"
import type { MeasureTextOptions, TextRunRange } from "flux:rendertree"

// How far over a whole pixel the height of the lines is still that pixel: the
// metrics of a line are 32 bit floats, and a line of 21 px sums to a hair more.
const HEIGHT_DRIFT = 1 / 64

// The most that rounding a height up adds to it.
const ROUNDING_ROOM = 1

/** The height of a field whose lines are `height` tall: whole pixels. */
export function fieldHeight(height: number): number {
  return Math.ceil(height - HEIGHT_DRIFT)
}

// The flow does not round, so the height it gives lacks what fieldHeight adds.
// Too little cuts the offset of a scroller at its end, so where a line can
// have a part of a pixel the text gets the most that can be missing: the first
// height is then less than a pixel over the last. Lines of one font are all as
// tall as the lines before the wrap; with runs a wrapped line has a height of
// its own.
function roundingRoom(props: EditorSizerProps): number {
  let whole =
    props.runs.length === 0 &&
    props.lines.every((l) => Math.abs(l.height - Math.round(l.height)) < HEIGHT_DRIFT)
  return whole ? 0 : ROUNDING_ROOM
}

export type EditorSizerProps = {
  text: string
  /** The lines of the text before it is wrapped: one per hard break. */
  lines: EditorLine[]
  /** Styled ranges over `text`, in text order. */
  runs: readonly TextRunRange[]
  font: MeasureTextOptions
  /** What the font of a blank last line changes from `font`. */
  lastLineFont?: MeasureTextOptions
  /** Px the lines keep free at their end, for the caret. */
  caretWidth: number
  minHeight: number
  maxHeight?: number
}

// A piece of the text in one style.
type Piece = { text: string; font: MeasureTextOptions }

// The lines that start at one x, as one text: a node per change of indent,
// not one per paragraph.
type Block = { x: number; pieces: Piece[] }

function blocksOf(props: EditorSizerProps): Block[] {
  let { text, lines, runs } = props
  let out: Block[] = []
  // The runs are walked once, over all the blocks.
  let run = 0
  for (let first = 0; first < lines.length;) {
    let { x, start } = lines[first]!
    let next = first + 1
    while (next < lines.length && lines[next]!.x === x) next++
    let end = lines[next - 1]!.end
    let pieces: Piece[] = []
    let at = start
    while (at < end) {
      while (run < runs.length && runs[run]!.end <= at) run++
      // The run over `at`, or a plain piece up to the next one.
      let { start: from, end: until, ...style } = runs[run] ?? { start: end, end }
      let to = Math.min(end, from <= at ? until : from)
      pieces.push({ text: text.slice(at, to), font: from <= at ? style : {} })
      at = to
    }
    // A text has no line after its last break; the field has one.
    let last = lines[next - 1]!
    if (last.start === last.end) pieces.push({ text: " ", font: props.lastLineFont ?? {} })
    out.push({ x, pieces })
    first = next
  }
  return out
}

export function EditorSizer(props: EditorSizerProps) {
  let blocks = createMemo(() => blocksOf(props))
  return (
    // No width of its own, so that a parent sized by its content does not
    // count the text; the minimum fills the field once it has a width.
    <view
      flexDirection="column"
      flexShrink={0}
      width={0}
      minWidth="100%"
      minHeight={props.minHeight}
      maxHeight={props.maxHeight}
      paddingBottom={roundingRoom(props)}
      opacity={0}
    >
      <For each={blocks()}>
        {(block) => (
          <text {...props.font} marginLeft={block.x} marginRight={props.caretWidth} flexShrink={0}>
            <For each={block.pieces}>{(piece) => <span {...piece.font}>{piece.text}</span>}</For>
          </text>
        )}
      </For>
    </view>
  )
}
