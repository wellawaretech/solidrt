// Lists in the RichTextEditor: the numbering, the marker and indent of each
// item, and the keys that change an item instead of the text.

import { test, expect } from "@solidrt/test"
import {
  createFocusNav,
  createDocumentBuffer,
  Button,
  indentBy,
  plainDocument,
  RichTextEditor,
} from "../src/index.ts"
import type {
  Attributes,
  Document,
  DocumentBuffer,
  DocumentRun,
  RichTextEditorProps,
} from "../src/index.ts"
import { listMarkers } from "../src/rich-text-lists.ts"
import { createSignal, flush, focusedNode, startTextInput } from "@solidrt/core"

const WIDTH = 320
const BULLET = "\u2022"
const SIZE = 20
const STEP = 2 * SIZE
const BUL: Attributes = { list: "bullet" }
const ORD: Attributes = { list: "ordered" }

let at = (block: Attributes, indent: number): Attributes => ({ ...block, indent })

function documentOf(...paragraphs: [text: string, block: Attributes][]): Document {
  return {
    ...plainDocument(paragraphs.map((p) => p[0]).join("\n")),
    blocks: paragraphs.map((p) => p[1]),
  }
}

type App = Parameters<Parameters<typeof test>[1]>[0]

// An editing editor (its text session is on), and what it is asked in the tests.
async function mountEditor(app: App, document: Document, props: Partial<RichTextEditorProps> = {}) {
  let editor!: DocumentBuffer
  await app.mount(() => (
    <view flexDirection="column" padding={10}>
      <RichTextEditor
        autoFocus
        defaultValue={document}
        editorRef={(e) => (editor = e)}
        layout={{ width: WIDTH, fontSize: SIZE }}
        {...props}
      />
    </view>
  ))
  await app.settle()
  startTextInput()
  await app.settle()
  return editor
}

// The box of the line or marker that says `text`; a line that ends its
// paragraph has the "\n" too.
let box = (app: App, text: string) =>
  app.findAll({ kind: "text" }).find((t) => t.text?.trimEnd() === text)!.box
let markersOf = (...blocks: Attributes[]) => listMarkers(blocks).map((m) => m?.text ?? null)

test("numbers count per level, go on over a bullet and restart after a plain paragraph", () => {
  expect(markersOf(ORD, ORD, BUL, ORD, {}, ORD)).toEqual(["1.", "2.", BULLET, "3.", null, "1."])
  // A level starts again below each item above it.
  expect(markersOf(ORD, at(ORD, 1), at(ORD, 1), at(ORD, 2), ORD, at(ORD, 1))).toEqual([
    "1.",
    "a.",
    "b.",
    "i.",
    "2.",
    "a.",
  ])
  // A bullet above restarts the level below it too.
  expect(markersOf(BUL, at(ORD, 1), BUL, at(ORD, 1))).toEqual([BULLET, "a.", BULLET, "a."])
  // The styles repeat, and an indented plain paragraph ends the list.
  expect(markersOf(at(ORD, 3), at({}, 3), at(ORD, 3))).toEqual(["1.", null, "1."])
  expect(markersOf({ list: "checked" }, { list: true })).toEqual([null, null])
})

test("letters and roman numbers", () => {
  let last = (n: number, level: number) =>
    markersOf(...Array.from({ length: n }, () => at(ORD, level))).at(-1)
  expect([1, 26, 27, 52, 53, 703].map((n) => last(n, 1))).toEqual([
    "a.",
    "z.",
    "aa.",
    "az.",
    "ba.",
    "aaa.",
  ])
  expect([4, 9, 14, 40, 99, 400, 1994, 3999, 4000].map((n) => last(n, 2))).toEqual([
    "iv.",
    "ix.",
    "xiv.",
    "xl.",
    "xcix.",
    "cd.",
    "mcmxciv.",
    "mmmcmxcix.",
    "4000.",
  ])
})

test("indents out of range are drawn in range", () => {
  let level = (indent: string | number) => (indentBy(0)({ indent }) as Attributes).indent
  expect([-1, 0, 2.7, 8, 1e9, Infinity, NaN, "3"].map(level)).toEqual([
    null,
    null,
    2,
    8,
    8,
    8,
    null,
    null,
  ] as never)
  expect(indentBy(1)({ indent: 8 })).toEqual({ indent: 8 })
  expect(indentBy(-1)({ indent: 1 })).toEqual({ indent: null })
})

test("an item starts one step in, its marker ends before the text on the same baseline", async (app) => {
  await mountEditor(
    app,
    documentOf(["plain", {}], ["item", BUL], ["nested", at(ORD, 1)], ["indented", { indent: 1 }]),
  )
  let left = box(app, "plain").x
  expect(box(app, "item").x).toBeCloseTo(left + STEP, 1)
  expect(box(app, "nested").x).toBeCloseTo(left + 2 * STEP, 1)
  expect(box(app, "indented").x).toBeCloseTo(left + STEP, 1)

  let marker = box(app, BULLET)
  expect(marker.x).toBeGreaterThan(left)
  expect(marker.x + marker.width).toBeLessThan(box(app, "item").x)
  // One font on the line: the same baseline is the same top.
  expect(marker.y).toBeCloseTo(box(app, "item").y, 1)
})

test("a wrapped item has one marker and keeps its indent", async (app) => {
  await mountEditor(app, documentOf(["an item with enough words in it to need a second line", BUL]))
  let lines = app.findAll({ kind: "text" }).filter((t) => t.text !== BULLET)
  expect(lines.length).toBeGreaterThan(1)
  expect(new Set(lines.map((l) => l.box.x)).size).toBe(1)
  expect(app.findAll({ kind: "text", text: BULLET }).length).toBe(1)
})

test("a heading item has a marker of its size, on an empty line too", async (app) => {
  let editor = await mountEditor(
    app,
    documentOf(["big", { ...ORD, heading: 1 }], ["", { ...ORD, heading: 1 }]),
  )
  let first = box(app, "1.")
  let second = box(app, "2.")
  expect(first.height).toBeGreaterThan(SIZE * 1.6)
  expect(second.height).toBeCloseTo(first.height, 1)
  // The empty line is as tall as it is with text in it, so typing moves nothing.
  editor.insertText("x")
  await app.settle()
  expect(box(app, "2.").y).toBeCloseTo(second.y, 1)
  expect(box(app, "x").height).toBeCloseTo(second.height, 1)
})

test("a list with a wide number gets the room for it, all of its items", async (app) => {
  let items = Array.from({ length: 100 }, (_, i): [string, Attributes] => [`item ${i + 1}`, ORD])
  await mountEditor(app, documentOf(["plain", {}], ...items, ["other", {}], ["short", ORD]))
  let left = box(app, "plain").x
  let wide = box(app, "100.")
  expect(wide.x).toBeGreaterThanOrEqual(left - 0.5)
  expect(wide.x + wide.width).toBeLessThan(box(app, "item 100").x)
  expect(box(app, "item 1").x).toBeCloseTo(box(app, "item 100").x, 1)
  expect(box(app, "item 1").x).toBeGreaterThan(left + STEP)
  // Another list keeps the step.
  expect(box(app, "short").x).toBeCloseTo(left + STEP, 1)
})

test("an edit above renumbers the items below", async (app) => {
  let editor = await mountEditor(app, documentOf(["one", ORD], ["two", ORD]))
  let y = box(app, "2.").y
  editor.setSelection(3, 3)
  await app.key("Enter")
  await app.type("new")
  expect(editor.document().blocks).toEqual([ORD, ORD, ORD])
  expect(box(app, "3.").y).toBeGreaterThan(y)
  expect(box(app, "3.").y).toBeCloseTo(box(app, "two").y, 1)
})

test("Enter in an empty item leaves the list, in one with text it adds an item", async (app) => {
  let editor = await mountEditor(app, documentOf(["one", at(ORD, 2)]))
  await app.key("Enter")
  expect(editor.document().blocks).toEqual([at(ORD, 2), at(ORD, 2)])
  await app.key("Enter")
  expect(editor.document().blocks).toEqual([at(ORD, 2), {}])
  expect(editor.value()).toBe("one\n")
  // Out of the list, it is a new line again.
  await app.key("Enter")
  expect(editor.value()).toBe("one\n\n")
})

test("an on-screen keyboard's newline leaves the list too", async (app) => {
  let editor = await mountEditor(app, documentOf(["one", BUL], ["", BUL], ["three", BUL]))
  editor.setSelection(4, 4)
  await app.type("\n")
  expect(editor.value()).toBe("one\n\nthree")
  expect(editor.document().blocks).toEqual([BUL, {}, BUL])
})

test("Backspace at the start goes up a level, then out of the list, then merges", async (app) => {
  let editor = await mountEditor(app, documentOf(["one", {}], ["two", at(BUL, 1)]))
  editor.setSelection(4, 4)
  await app.key("Backspace")
  expect(editor.document().blocks[1]).toEqual(BUL)
  await app.key("Backspace")
  expect(editor.document().blocks[1]).toEqual({})
  expect(editor.value()).toBe("one\ntwo")
  await app.key("Backspace")
  expect(editor.value()).toBe("onetwo")
})

test("Backspace works on the first paragraph, and only at a caret", async (app) => {
  let editor = await mountEditor(app, documentOf(["one", BUL]))
  // The caret end of the range is at the start: still a range to delete.
  editor.setSelection(2, 0)
  await app.key("Backspace")
  expect([editor.value(), editor.document().blocks[0]]).toEqual(["e", BUL] as never)
  await app.key("Backspace")
  expect([editor.value(), editor.document().blocks[0]]).toEqual(["e", {}] as never)
})

test("Tab changes the level of the selected items", async (app) => {
  let editor = await mountEditor(app, documentOf(["one", BUL], ["two", at(BUL, 1)], ["three", BUL]))
  editor.setSelection(1, 5)
  await app.key("Tab")
  expect(editor.document().blocks).toEqual([at(BUL, 1), at(BUL, 2), BUL])
  await app.key("Tab", { shift: true })
  await app.key("Tab", { shift: true })
  expect(editor.document().blocks).toEqual([BUL, BUL, BUL])
  expect(editor.value()).toBe("one\ntwo\nthree")
})

// An editor under the focus navigation, with a button after it.
async function mountNav(
  app: App,
  document: Document,
  props: Partial<RichTextEditorProps> = {},
  editing = true,
) {
  let editor!: DocumentBuffer
  let field!: { id: number }
  function Screen() {
    let nav = createFocusNav()
    return (
      <view flexDirection="column" {...nav.handlers}>
        <RichTextEditor
          autoFocus
          ref={(n) => (field = n)}
          editorRef={(e) => (editor = e)}
          defaultValue={document}
          {...props}
        />
        <Button>Next</Button>
      </view>
    )
  }
  await app.mount(() => <Screen />)
  await app.settle()
  if (editing) startTextInput()
  await app.settle()
  return { editor, inField: () => focusedNode() === field.id }
}

test("Tab in a list stays in the field", async (app) => {
  let { editor, inField } = await mountNav(app, documentOf(["one", BUL]))
  await app.key("Tab")
  expect(inField()).toBe(true)
  expect(editor.document().blocks).toEqual([at(BUL, 1)])
  // Nothing is left to take back after one: the key moves the focus on.
  await app.key("Tab", { shift: true })
  expect(inField()).toBe(true)
  await app.key("Tab", { shift: true })
  expect(inField()).toBe(false)
})

test("Tab outside a list moves the focus", async (app) => {
  let { editor, inField } = await mountNav(app, documentOf(["one", {}]))
  await app.key("Tab")
  expect(inField()).toBe(false)
  expect(editor.document().blocks).toEqual([{}])
})

test("tabIndents={false} leaves Tab to the focus navigation", async (app) => {
  let { editor, inField } = await mountNav(app, documentOf(["one", BUL]), { tabIndents: false })
  await app.key("Tab")
  expect(inField()).toBe(false)
  expect(editor.document().blocks).toEqual([BUL])
})

test("the keys work on a controlled value", async (app) => {
  let [value, setValue] = createSignal(documentOf(["one", at(BUL, 1)]))
  await app.mount(() => <RichTextEditor autoFocus value={value()} onInput={setValue} />)
  await app.settle()
  startTextInput()
  await app.key("Tab")
  expect(value().blocks).toEqual([at(BUL, 2)])
  await app.key("Enter")
  await app.key("Enter")
  expect(value().blocks).toEqual([at(BUL, 2), {}])
})

test("the placeholder gives way to the marker of an empty item", async (app) => {
  let [value, setValue] = createSignal(documentOf(["", {}]))
  await app.mount(() => <RichTextEditor placeholder="Write here" value={value()} />)
  await app.settle()
  expect(app.find({ text: "Write here" }).exists).toBe(true)
  setValue(documentOf(["", BUL]))
  await app.settle()
  expect(app.find({ text: "Write here" }).exists).toBe(false)
  expect(app.find({ text: BULLET }).exists).toBe(true)
})

test("the buffer does what it is told, and formatBlock takes a function", () => {
  let buffer = createDocumentBuffer({ defaultValue: documentOf(["", BUL], ["two", at(ORD, 8)]) })
  buffer.setSelection(0, 0)
  expect(buffer.blockAttributes()).toEqual(BUL)
  buffer.insertText("\n")
  expect(buffer.document().blocks).toEqual([BUL, BUL, at(ORD, 8)])
  buffer.setSelection(0, buffer.value().length)
  expect(buffer.blockAttributes()).toEqual(at(ORD, 8))
  buffer.formatBlock(indentBy(1))
  expect(buffer.document().blocks).toEqual([at(BUL, 1), at(BUL, 1), at(ORD, 8)])
  buffer.formatBlock({ list: null })
  flush()
  expect(buffer.document().blocks).toEqual([{ indent: 1 }, { indent: 1 }, { indent: 8 }])
})

test("Enter at the start of an item with text adds an item above", async (app) => {
  let editor = await mountEditor(app, documentOf(["one", BUL]))
  editor.setSelection(0, 0)
  await app.key("Enter")
  expect(editor.value()).toBe("\none")
  expect(editor.document().blocks).toEqual([BUL, BUL])
})

test("a pasted newline is text, not Enter", async (app) => {
  let editor = await mountEditor(app, documentOf(["", BUL]))
  app.setClipboard({ text: "\n" })
  await app.key("v", { ctrl: true })
  await app.settle()
  expect(editor.value()).toBe("\n")
  expect(editor.document().blocks).toEqual([BUL, BUL])
})

test("Tab with the caret beside the list moves every selected paragraph", async (app) => {
  let editor = await mountEditor(app, documentOf(["item", BUL], ["plain", {}]))
  // The range starts in the item, and the caret is in the plain paragraph.
  editor.setSelection(1, 6)
  await app.key("Tab")
  expect(editor.document().blocks).toEqual([at(BUL, 1), { indent: 1 }])
})

test("Tab at the deepest level keeps the key and reports no edit", async (app) => {
  let edits = 0
  let { editor, inField } = await mountNav(app, documentOf(["one", at(BUL, 8)]), {
    onInput: () => edits++,
  })
  await app.key("Tab")
  expect(inField()).toBe(true)
  expect(edits).toBe(0)
  await app.key("Tab", { shift: true })
  expect(edits).toBe(1)
  expect(editor.document().blocks).toEqual([at(BUL, 7)])
})

test("a format on a mounted editor reaches the drawn line", async (app) => {
  let editor = await mountEditor(app, documentOf(["some words", BUL]))
  editor.setSelection(5, 10)
  await app.settle()
  let drawn = async () => {
    await app.settle()
    let line = app.findAll({ kind: "text" }).find((t) => t.text?.trimEnd() === "some words")!
    return [...line.pixels().data].join()
  }
  let plain = await drawn()
  // The spans keep their text and change only their style; a color changes no
  // geometry either, so nothing but the span itself can show it.
  editor.format({ color: "#ff0000" })
  let red = await drawn()
  expect(red).not.toBe(plain)
  // The same pieces of text in another style.
  editor.format({ color: "#0000ff" })
  expect(await drawn()).not.toBe(red)
  editor.format({ color: null })
  expect(await drawn()).toBe(plain)
  editor.format({ bold: true })
  expect(await drawn()).not.toBe(plain)
  editor.format({ bold: null })
  expect(await drawn()).toBe(plain)
})

// A line of a controlled editor before and after a change in one step, and of
// an editor built with the changed document.
async function changeAndRebuild(app: App, documents: [Document, Document], read: () => unknown) {
  let [value, setValue] = createSignal(documents[0])
  let [build, setBuild] = createSignal(0)
  await app.mount(() => (
    <view width={WIDTH}>{(build(), (<RichTextEditor value={value()} />))}</view>
  ))
  await app.settle()
  let before = read()
  setValue(documents[1])
  await app.settle()
  let changed = read()
  setBuild(1)
  await app.settle()
  return { before, changed, rebuilt: read() }
}

test("a heading set on a mounted line draws as on a new editor", async (app) => {
  let text = "iiii wwww"
  let plain = plainDocument(text)
  // The runs are the same array, so only the block says that the line changed.
  let pixels = () => {
    let line = app.findAll({ kind: "text" }).find((t) => t.text?.trimEnd() === text)!
    return [...line.pixels().data].join()
  }
  let { before, changed, rebuilt } = await changeAndRebuild(
    app,
    [
      { ...plain, blocks: [{}] },
      { ...plain, blocks: [{ heading: 3 }] },
    ],
    pixels,
  )
  expect(changed).not.toBe(before)
  expect(changed).toBe(rebuilt)
})

test("bold that moves to another word moves the geometry with it", async (app) => {
  let text = "iiii wwww"
  let bold = (start: number, end: number): Document => ({
    ...plainDocument(text),
    runs: [
      { start: 0, end: start, attributes: {} },
      { start, end, attributes: { bold: true } },
      { start: end, end: text.length, attributes: {} },
    ].filter((r) => r.end > r.start) as DocumentRun[],
  })
  // One bold run of the same length before and after, on words of another width.
  let { before, changed, rebuilt } = await changeAndRebuild(
    app,
    [bold(0, 4), bold(5, 9)],
    () => box(app, text).width,
  )
  expect(changed).toBeGreaterThan(before as number)
  expect(changed).toBe(rebuilt)
})

test("the first layout gives the editor the height that it keeps", async (app) => {
  let words = (n: number) => Array.from({ length: n }, (_, i) => `word${i}`).join(" ")
  let documents: Document[] = [
    documentOf([words(40), BUL], [words(30), at(ORD, 2)], [words(30), {}]),
    documentOf([words(20), { heading: 1 }], ["", { heading: 1 }], [words(20), { heading: 2 }]),
    documentOf([words(20), BUL], ["", { heading: 1 }]),
    documentOf(["", { heading: 1 }]),
    {
      ...documentOf([words(30), {}], [words(30), at(BUL, 1)]),
      runs: [
        { start: 0, end: 50, attributes: {} },
        { start: 50, end: 300, attributes: { bold: true } },
        { start: 300, end: 9 + words(30).length * 2, attributes: { code: true } },
      ],
    },
  ]
  let heights: number[][] = documents.map(() => [])
  await app.mount(() => (
    <view flexDirection="column">
      {documents.map((document, i) => (
        <view width={WIDTH} flexDirection="column" onResize={(e) => heights[i]!.push(e.height)}>
          <RichTextEditor value={document} layout={{ fontSize: 15, lineHeight: 1.37 }} />
        </view>
      ))}
    </view>
  ))
  await app.settle()
  for (let heard of heights) {
    // The field rounds up to a whole pixel, and the first height allows for it.
    let more = heard[0]! - heard.at(-1)!
    expect(more).toBeGreaterThan(-0.02)
    expect(more).toBeLessThan(1.02)
  }
})

test("Tab on a list item moves the focus when the user is not editing", async (app) => {
  let { editor, inField } = await mountNav(app, documentOf(["one", BUL]), {}, false)
  await app.key("Tab")
  expect(inField()).toBe(false)
  expect(editor.document().blocks).toEqual([BUL])
})

test("setDocument drops the typing attributes, and formatBlock fills missing blocks", () => {
  let buffer = createDocumentBuffer({ defaultValue: plainDocument("abc") })
  buffer.format({ bold: true })
  buffer.setDocument(plainDocument("xyz"))
  expect(buffer.attributes()).toEqual({})

  buffer.setDocument({ ...plainDocument("a\nb"), blocks: [BUL] })
  buffer.setSelection(0, 3)
  buffer.formatBlock(indentBy(1))
  expect(buffer.document().blocks).toEqual([at(BUL, 1), { indent: 1 }])
})

test("runs that are out of order lose no text", async (app) => {
  let text = "aa\nbb\ncc"
  let runs: DocumentRun[] = [
    { start: 3, end: 8, attributes: {} },
    { start: 0, end: 3, attributes: { bold: true } },
  ]
  await mountEditor(app, { text, runs, blocks: [{}, {}, {}] })
  for (let line of ["aa", "bb", "cc"]) expect(box(app, line).width).toBeGreaterThan(0)
})

test("runs that overlap lose no text, and the first one has the shared part", async (app) => {
  let text = "aaaa bbbb"
  let bold = (runs: DocumentRun[]): Document => ({ text, runs, blocks: [{}] })
  let width = async (document: Document) => {
    setValue(document)
    await app.settle()
    return box(app, text).width
  }
  let run = (start: number, end: number, attributes: Attributes) => ({ start, end, attributes })
  let [value, setValue] = createSignal(bold([]))
  await app.mount(() => <RichTextEditor value={value()} layout={{ width: WIDTH }} />)
  let expected = await width(bold([run(0, 6, { bold: true }), run(6, 9, { code: true })]))
  expect(await width(bold([run(0, 6, { bold: true }), run(3, 9, { code: true })]))).toBe(expected)
})

test("setDocument puts the caret at the end of the new text", () => {
  let buffer = createDocumentBuffer()
  buffer.setDocument(documentOf(["a longer text", {}]))
  expect(buffer.caret()).toBe("a longer text".length)
})

test("the placeholder of an indented paragraph starts where its text will", async (app) => {
  let place = async (block: Attributes) => {
    setValue(documentOf(["", block]))
    await app.settle()
    return box(app, "Write here").x
  }
  let [value, setValue] = createSignal(documentOf(["", {}]))
  await app.mount(() => (
    <RichTextEditor
      placeholder="Write here"
      value={value()}
      layout={{ width: WIDTH, fontSize: SIZE }}
    />
  ))
  let left = await place({})
  expect(await place({ indent: 2 })).toBeCloseTo(left + 2 * STEP, 1)
})
