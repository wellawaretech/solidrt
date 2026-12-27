// createTextEditorLayout's `mask`: the lines carry one mask character per
// grapheme and its geometry, and every offset is into the real text.

import { test, expect } from "@solidrt/test"
import { measureText, untrack } from "@solidrt/core"
import { createTextEditorLayout, type TextEditorLayout } from "@solidrt/core/text-input"

const FONT = { fontSize: 16, lineHeight: 1.3 }
const DOT = "\u2022"
const FAMILY = "\u{1F468}\u200D\u{1F469}\u200D\u{1F467}"
const FLAG = "\u{1F1F3}\u{1F1F1}"
const ACCENT = "e\u0301"

type App = Parameters<Parameters<typeof test>[1]>[0]

async function layoutOf(
  app: App,
  text: string,
  options: { mask?: string; caret?: number; wrap?: boolean; width?: number } = {},
): Promise<TextEditorLayout> {
  let editor!: TextEditorLayout
  await app.mount(() => {
    let node: { id: number } | undefined
    editor = createTextEditorLayout(
      () => node,
      () => ({ text, font: FONT, caret: options.caret ?? 0, wrap: options.wrap ?? false, mask: options.mask }),
    )
    return <view ref={(n: { id: number }) => (node = n)} width={options.width ?? 300} height={40} />
  })
  await app.settle()
  return editor
}

test("a mask draws one character per grapheme and steps over whole ones", async app => {
  // "ffi" is a ligature in many fonts: still three characters.
  let text = "ffi" + FAMILY + FLAG + ACCENT
  let editor = await layoutOf(app, text, { mask: DOT })
  expect(editor.lines().length).toBe(1)
  expect(editor.lines()[0]!.text).toBe(DOT.repeat(6))
  expect(editor.lines()[0]!.start).toBe(0)
  expect(editor.lines()[0]!.end).toBe(text.length)

  let bounds = [0]
  while (bounds[bounds.length - 1]! < text.length) bounds.push(editor.step(bounds[bounds.length - 1]!, "right"))
  let family = 3 + FAMILY.length
  let flag = family + FLAG.length
  expect(bounds).toEqual([0, 1, 2, 3, family, flag, text.length])
  for (let i = bounds.length - 1; i > 0; i--) expect(editor.step(bounds[i]!, "left")).toBe(bounds[i - 1]!)
})

test("the geometry of a masked text is the mask's", async app => {
  let text = "iW" + FAMILY + "i"
  let end = 2 + FAMILY.length
  let editor = await layoutOf(app, text, { mask: DOT, caret: end })
  let dots = measureText(DOT.repeat(4), FONT).width
  expect(Math.abs(editor.caret().x - (dots * 3) / 4)).toBeLessThan(1)
  // A tap just right of the third dot's end is the offset after the emoji.
  expect(editor.offsetAtX(0, (dots * 3) / 4 + 1)).toBe(end)
  let [rect] = editor.selectionRects(2, end)
  expect(Math.abs(rect!.x - dots / 2)).toBeLessThan(1)
  expect(Math.abs(rect!.width - dots / 4)).toBeLessThan(1)
})

test("a mask hides a line break too", async app => {
  let editor = await layoutOf(app, "a\nb\r\nc\n", { mask: DOT })
  expect(editor.lines().map(line => line.text)).toEqual([DOT.repeat(6)])
})

test("a wrapped mask tiles the text over its lines", async app => {
  let text = ("ab" + FAMILY).repeat(8)
  let editor = await layoutOf(app, text, { mask: DOT, wrap: true, width: 60 })
  let lines = editor.lines()
  expect(lines.length).toBeGreaterThan(1)
  expect(lines.map(line => line.text).join("")).toBe(DOT.repeat(24))
  expect(lines[0]!.start).toBe(0)
  for (let i = 1; i < lines.length; i++) expect(lines[i]!.start).toBe(lines[i - 1]!.end)
  expect(lines[lines.length - 1]!.end).toBe(text.length)
})

test("an empty masked text has its blank line", async app => {
  let editor = await layoutOf(app, "", { mask: DOT })
  expect(editor.lines().map(line => line.text)).toEqual([""])
})

test("without a mask a line's text is the text's own", async app => {
  let editor = await layoutOf(app, "one\ntwo")
  expect(editor.lines().map(line => line.text)).toEqual(["one\n", "two"])
})

test("a mask of more than one character throws", async app => {
  let error = await app.mountFails(() => {
    let editor = createTextEditorLayout(
      () => undefined,
      () => ({ text: "a", font: FONT, caret: 0, wrap: false, mask: "ab" }),
    )
    untrack(() => editor.lines())
    return <view />
  })
  expect(error.message).toContain("mask must be one character")
})
