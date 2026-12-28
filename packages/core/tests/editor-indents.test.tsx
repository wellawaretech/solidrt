// createTextEditorLayout's `indents`: a paragraph's lines start at its indent
// and wrap at what is left, and every x in and out counts it. Plus the first
// layout, which must not break the text at a width nobody has measured yet.

import { test, expect } from "@solidrt/test"
import {
  createEffect,
  createSignal,
  flush,
  For,
  getLayoutBox,
  measureText,
  onLayout,
  prepareText,
} from "@solidrt/core"
import {
  createTextEditorLayout,
  type EditorLine,
  type TextEditorLayout,
  type TextEditorLayoutInput,
} from "@solidrt/core/text-input"

const FONT = { fontSize: 16, lineHeight: 1.5 }
const WIDTH = 200
const INDENT = 40
const LONG = "some words that are long enough to wrap at least once"

type App = Parameters<Parameters<typeof test>[1]>[0]

async function mountLayout(
  app: App,
  input: () => Partial<TextEditorLayoutInput> & { text: string },
  width: () => number = () => WIDTH,
) {
  let editor!: TextEditorLayout
  let counts: number[] = []
  await app.mount(() => {
    let node: { id: number } | undefined
    editor = createTextEditorLayout(
      () => node,
      () => ({ font: FONT, caret: 0, wrap: true, ...input() }),
    )
    createEffect(
      () => editor.lines().length,
      (count) => {
        counts.push(count)
      },
    )
    return (
      <view flexDirection="row">
        <view ref={(n: { id: number }) => (node = n)} width={width()} height={400} />
      </view>
    )
  })
  await app.settle()
  return { editor, counts }
}

let shape = (l: EditorLine) => ({
  start: l.start,
  end: l.end,
  x: l.x,
  y: l.y,
  height: l.height,
  width: l.width,
  paragraph: l.paragraph,
})

test("the first layout places no more lines than the settled one", async (app) => {
  let text = Array.from({ length: 20 }, () => LONG).join("\n")
  let { editor, counts } = await mountLayout(app, () => ({ text }))
  let settled = editor.lines().length
  expect(settled).toBeGreaterThan(20)
  expect(Math.max(...counts)).toBe(settled)
})

test("a box of no width breaks nothing, and the first width does", async (app) => {
  let [width, setWidth] = createSignal(0)
  let { editor, counts } = await mountLayout(app, () => ({ text: LONG }), width)
  expect(editor.lines().length).toBe(1)
  setWidth(WIDTH)
  await app.settle()
  let wrapped = editor.lines().length
  expect(wrapped).toBeGreaterThan(1)
  setWidth(0)
  await app.settle()
  expect(editor.lines().length).toBe(wrapped)
  expect(Math.max(...counts)).toBe(wrapped)
})

test("a paragraph wraps at the width its indent leaves", async (app) => {
  let { editor } = await mountLayout(app, () => ({
    text: LONG + "\n" + LONG,
    indents: [0, INDENT],
  }))
  let lines = editor.lines()
  let of = (paragraph: number) => lines.filter((l) => l.paragraph === paragraph)
  expect(of(0).every((l) => l.x === 0)).toBe(true)
  expect(of(1).every((l) => l.x === INDENT)).toBe(true)
  for (let line of lines) expect(line.x + line.width).toBeLessThanOrEqual(WIDTH)

  // The indented paragraph breaks as the same text does in a narrower field.
  let words = (ls: EditorLine[]) => ls.map((l) => l.text.trimEnd())
  expect(words(of(1))).not.toEqual(words(of(0)))
})

test("an indented paragraph breaks as a field that is narrower by the indent", async (app) => {
  let [indents, setIndents] = createSignal<number[]>([INDENT])
  let [width, setWidth] = createSignal(WIDTH)
  let { editor } = await mountLayout(app, () => ({ text: LONG, indents: indents() }), width)
  let indented = editor.lines().map((l) => l.text)
  setIndents([0])
  setWidth(WIDTH - INDENT)
  await app.settle()
  expect(editor.lines().map((l) => l.text)).toEqual(indented)
})

test("the caret, the nearest stop and the selection count the indent", async (app) => {
  let text = "ab\ncd\n"
  let [caret, setCaret] = createSignal(0)
  let { editor } = await mountLayout(app, () => ({
    text,
    indents: [0, INDENT, 2 * INDENT],
    caret: caret(),
  }))
  let at = (offset: number) => {
    setCaret(offset)
    flush()
    return editor.caret().x
  }
  let c = measureText("c", FONT).width
  expect(at(0)).toBe(0)
  expect(at(3)).toBe(INDENT)
  expect(at(4)).toBeCloseTo(INDENT + c, 1)
  // The blank last line is a paragraph too.
  expect(editor.lines().length).toBe(3)
  expect(at(text.length)).toBe(2 * INDENT)

  // Left of the text (where a marker sits) is the line's start.
  expect(editor.offsetAtX(1, 0)).toBe(3)
  expect(editor.offsetAtX(1, INDENT + c)).toBe(4)

  let rects = editor.selectionRects(0, text.length - 1)
  expect(rects.map((r) => r.x)).toEqual([0, INDENT])
  // A line the selection goes on past reaches a space beyond its ink.
  let whole = editor.selectionRects(3, text.length)
  expect(whole[0]!.x).toBe(INDENT)
  expect(whole[0]!.width).toBeCloseTo(editor.lines()[1]!.width + measureText(" ", FONT).width, 1)
})

test("only a newline ends a paragraph", async (app) => {
  // U+2028 breaks the line and stays in the paragraph.
  let { editor } = await mountLayout(app, () => ({
    text: "a\u2028b\nc\u2028",
    indents: [INDENT, 0],
  }))
  expect(editor.lines().map((l) => [l.paragraph, l.x])).toEqual([
    [0, INDENT],
    [0, INDENT],
    [1, 0],
    [1, 0],
  ])
})

test("a word wider than its paragraph's room splits by that room", async (app) => {
  let word = "x".repeat(60)
  let { editor } = await mountLayout(app, () => ({
    text: word + "\n" + word,
    indents: [0, WIDTH / 2],
  }))
  let count = (paragraph: number) => editor.lines().filter((l) => l.paragraph === paragraph).length
  expect(count(1)).toBeGreaterThan(count(0))
  for (let line of editor.lines()) expect(line.x + line.width).toBeLessThanOrEqual(WIDTH)
  expect(
    editor
      .lines()
      .map((l) => l.text)
      .join(""),
  ).toBe(word + "\n" + word)
})

test("a word that fits its field and not its paragraph's room splits", async (app) => {
  let word = "x".repeat(20)
  let width = measureText(word, FONT).width
  expect(width).toBeLessThan(WIDTH)
  expect(width).toBeGreaterThan(WIDTH / 2)
  let { editor } = await mountLayout(app, () => ({
    text: word + "\n" + word,
    indents: [0, WIDTH / 2],
  }))
  expect(editor.lines().map((l) => l.paragraph)).toEqual([0, 1, 1])
  for (let line of editor.lines()) expect(line.x + line.width).toBeLessThanOrEqual(WIDTH)
})

test("every width gives the lines a fresh layout gives", async (app) => {
  // The text has a word that splits at the narrow widths only.
  let text = LONG + "\n" + "unbreakablewordhere and more\n" + LONG
  let indents = [0, INDENT, 2 * INDENT]
  let [width, setWidth] = createSignal(300)
  let [fresh, setFresh] = createSignal<TextEditorLayout | undefined>(undefined, {
    ownedWrite: true,
  })
  let editor!: TextEditorLayout
  function Field(props: { layout: (e: TextEditorLayout) => void }) {
    let node: { id: number } | undefined
    props.layout(
      createTextEditorLayout(
        () => node,
        () => ({ text, font: FONT, caret: 0, wrap: true, indents }),
      ),
    )
    return <view ref={(n: { id: number }) => (node = n)} width={width()} height={200} />
  }
  let [round, setRound] = createSignal(0)
  await app.mount(() => (
    <view>
      <Field layout={(e) => (editor = e)} />
      {(round(), (<Field layout={(e) => setFresh(e)} />))}
    </view>
  ))
  // Down and up again: a line can stop fitting, and a word can fit again.
  let widths = Array.from({ length: 30 }, (_, i) => 300 - 7 * i)
  for (let w of [...widths, ...widths.toReversed()]) {
    setWidth(w)
    setRound((n) => n + 1)
    await app.settle()
    expect(editor.lines().map(shape)).toEqual(fresh()!.lines().map(shape))
  }
})

test("an equal list of indents keeps the lines, a changed one moves its own", async (app) => {
  let [indents, setIndents] = createSignal([0, INDENT])
  let { editor } = await mountLayout(app, () => ({ text: "ab\ncd", indents: indents() }))
  let before = editor.lines()
  setIndents([0, INDENT])
  await app.settle()
  expect(editor.lines()).toBe(before)
  setIndents([0, 2 * INDENT])
  await app.settle()
  expect(editor.lines()[0]).toBe(before[0])
  expect(editor.lines()[1]!.x).toBe(2 * INDENT)
})

test("the blank last line takes the font given for it", async (app) => {
  let big = { ...FONT, fontSize: 28 }
  let [last, setLast] = createSignal<typeof big | undefined>(undefined)
  let { editor } = await mountLayout(app, () => ({ text: "ab\n", lastLineFont: last() }))
  expect(editor.lines()[1]!.height).toBe(measureText(" ", FONT).height)
  setLast(big)
  await app.settle()
  expect(editor.lines()[1]!.height).toBe(measureText(" ", big).height)
  expect(editor.lines()[1]!.ascent).toBeGreaterThan(editor.lines()[0]!.ascent)
})

test("a field that does not wrap scrolls to the end of an indented line", async (app) => {
  let text = "x".repeat(60)
  let { editor } = await mountLayout(app, () => ({
    text,
    wrap: false,
    indents: [INDENT],
    caret: text.length,
    caretWidth: 1,
  }))
  expect(editor.scrollX()).toBeCloseTo(INDENT + editor.lines()[0]!.width + 1 - WIDTH, 1)
})

test("a line's ascent is the one of its highest run", async (app) => {
  let big = 28
  // Runs by reference: the layout shapes again for another array.
  let runs = [{ start: 6, end: 9, fontSize: big }]
  let { editor } = await mountLayout(app, () => ({ text: "small big\nsmall", runs }))
  let ascentOf = (fontSize: number) => prepareText("x", { ...FONT, fontSize }).ascent[0]!
  expect(editor.lines().map((l) => l.ascent)).toEqual([ascentOf(big), ascentOf(FONT.fontSize)])
})

test("a box of a fixed height scrolls to the caret in the first frame", async (app) => {
  // Two unwrapped lines fit the box and the wrapped ones do not; the box stays
  // the same, so no later layout pass comes to put it right.
  let height = 60
  let editor!: TextEditorLayout
  let text = LONG + "\n" + LONG
  await app.mount(() => {
    let node: { id: number } | undefined
    editor = createTextEditorLayout(
      () => node,
      () => ({ text, font: FONT, caret: text.length, wrap: true }),
    )
    return <view ref={(n: { id: number }) => (node = n)} width={WIDTH} height={height} />
  })
  let caret = editor.caret()
  expect(caret.y + caret.height).toBeGreaterThan(height)
  expect(editor.scrollY()).toBeCloseTo(caret.y + caret.height - height, 1)
})

// The line count of a <text> at each width, and the lines of an editor there.
async function besideText(
  app: App,
  widths: number[],
  input: Omit<TextEditorLayoutInput, "font" | "caret" | "wrap">,
  content: () => any,
) {
  let editors: TextEditorLayout[] = []
  let flows: number[] = []
  await app.mount(() => (
    <view flexDirection="column" alignItems="flex-start">
      {widths.map((width, i) => {
        let node: { id: number } | undefined
        editors[i] = createTextEditorLayout(
          () => node,
          () => ({ ...input, font: FONT, caret: 0, wrap: true }),
        )
        return (
          <>
            <view ref={(n: { id: number }) => (node = n)} width={width} height={10} />
            <text width={width} {...FONT} onResize={(e) => (flows[i] = e.height)}>
              {content()}
            </text>
          </>
        )
      })}
    </view>
  ))
  await app.settle()
  let line = measureText("x", FONT).height
  return editors.map((editor, i) => ({
    lines: editor.lines(),
    texts: editor.lines().map((l) => l.text),
    flow: Math.round(flows[i]! / line),
  }))
}

test("a word wider than the line breaks where a <text> breaks it", async (app) => {
  let bold = { fontWeight: 700 as const }
  let runs = [
    { start: 2, end: 6, ...bold },
    { start: 7, end: 8, ...bold },
  ]
  // Each width in turn holds one letter, then more of them.
  let found = await besideText(app, [4, 13, 30, 60], { text: "wide wood", runs }, () => (
    <>
      wi<span {...bold}>de w</span>o<span {...bold}>o</span>d
    </>
  ))
  for (let { texts, flow } of found) expect(texts.length).toBe(flow)
  // No space on a line of its own, and no two letters kept together by a run's end.
  expect(found[0]!.texts).toEqual(["w", "i", "d", "e ", "w", "o", "o", "d"])
})

test("white space after a letter of a split word hangs, however much there is", async (app) => {
  let text = "xxxxxx  x\u00a0\u00a0\u00a0xx   "
  // Room for exactly two letters, and one with some to spare.
  let two = measureText("xx", FONT).width
  let found = await besideText(app, [4, two, two + 3], { text }, () => text)
  for (let { lines, texts, flow } of found) {
    expect(texts.length).toBe(flow)
    // The width of a line is its ink.
    for (let l of lines)
      expect(l.width).toBeLessThanOrEqual(measureText(l.text.trimEnd(), FONT).width + 0.1)
  }
  expect(found[1]!.texts).toEqual(["xx", "xx", "xx  ", "x\u00a0\u00a0\u00a0", "xx   "])
})

test("white space that starts a run hangs too", async (app) => {
  let bold = { fontWeight: 700 as const }
  // No-break spaces: they do not end the word, so they stand inside its ink.
  let text = "xx\u00a0\u00a0xx"
  // Room for one letter, and not for a space after it.
  let width = measureText("x", { ...FONT, ...bold }).width + 1
  let [found] = await besideText(
    app,
    [width],
    { text, runs: [{ start: 2, end: 6, ...bold }] },
    () => (
      <>
        xx<span {...bold}>{"\u00a0\u00a0xx"}</span>
      </>
    ),
  )
  expect(found!.texts.length).toBe(found!.flow)
  expect(found!.texts).toEqual(["x", "x\u00a0\u00a0", "x", "x"])
})

test("a mask breaks as its dots do, not where the hidden text has spaces", async (app) => {
  let text = "a b c d e f g h "
  let dots = "\u2022".repeat(text.length)
  let width = measureText("\u2022\u2022\u2022", FONT).width + 1
  let [found] = await besideText(app, [width], { text, mask: "\u2022" }, () => dots)
  expect(found!.texts.length).toBe(found!.flow)
  expect(found!.texts.slice(0, -1).every((t) => t.length === 3)).toBe(true)
  for (let l of found!.lines) expect(l.width).toBeLessThanOrEqual(width)
})

// An editor that grows with its text, made as the doc comment of
// createTextEditorLayout says: the text in the flow until there is a width.
function OwnEditor(props: { text: string; heard: number[] }) {
  let node: { id: number } | undefined
  let editor = createTextEditorLayout(
    () => node,
    () => ({
      text: props.text,
      font: FONT,
      caret: 0,
      caretWidth: 1,
      wrap: true,
      indents: [INDENT],
    }),
  )
  let [ready, setReady] = createSignal(false)
  let off = onLayout(() => {
    let box = node && getLayoutBox(node)
    if (!box || box.width === 0) return
    setReady(true)
    off()
  })
  let height = () => {
    let last = editor.lines().at(-1)!
    return last.y + last.height
  }
  let blank = () => (props.text === "" || props.text.endsWith("\n") ? " " : "")
  let [first, ...rest] = props.text.split(/(?<=^[^\n]*\n)/)
  return (
    <view
      ref={(n: { id: number }) => (node = n)}
      flexDirection="column"
      flexShrink={0}
      height={ready() ? height() : undefined}
      onResize={(e) => props.heard.push(e.height)}
    >
      {ready() ? (
        <For each={editor.lines()} keyed={false}>
          {(line) => (
            <d-text anchorX="start" x={line().x} y={line().y} {...FONT}>
              {line().text}
            </d-text>
          )}
        </For>
      ) : (
        <view flexDirection="column" opacity={0} width={0} minWidth="100%" paddingRight={1}>
          <text {...FONT} marginLeft={INDENT}>
            {(first ?? "") + (rest.length === 0 ? blank() : "")}
          </text>
          {rest.length > 0 ? <text {...FONT}>{rest.join("") + blank()}</text> : null}
        </view>
      )}
    </view>
  )
}

test("an editor made as the docs say has its height from the first layout", async (app) => {
  let texts = [LONG, "", LONG + "\n", LONG + "\n" + LONG + "\n\n" + LONG]
  // Widths at which the pixel of the caret matters are among them.
  let cases = texts.flatMap((text) =>
    Array.from({ length: 30 }, (_, i) => ({ text, width: 150 + i, heard: [] as number[] })),
  )
  await app.mount(() => (
    <view flexDirection="column">
      {cases.map((c) => (
        <view width={c.width} flexDirection="column">
          <OwnEditor text={c.text} heard={c.heard} />
        </view>
      ))}
    </view>
  ))
  await app.settle()
  for (let { heard } of cases) expect(heard[0]).toBeCloseTo(heard.at(-1)!, 1)
})

test("an editor made as the docs say takes no width from its text", async (app) => {
  let heard: number[] = []
  let widths: number[] = []
  await app.mount(() => (
    <view flexDirection="row" width={300}>
      <text width={50}>side</text>
      <view flexDirection="column" flexGrow={1} onResize={(e) => widths.push(e.width)}>
        <OwnEditor text={LONG} heard={heard} />
      </view>
    </view>
  ))
  await app.settle()
  expect(widths).toEqual([250])
  expect(heard[0]).toBeCloseTo(heard.at(-1)!, 1)
})
