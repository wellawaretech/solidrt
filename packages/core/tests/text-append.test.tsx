// Appending to a long <text> costs its last paragraph, not the text: the
// layout breaks again from the paragraph the change starts in, the glyph
// record makes the blocks of lines it changed, and a frame draws the
// blocks near the screen. The picture is the one a text made fresh draws.

import { test, expect } from "@solidrt/test"
import { createSignal, For } from "@solidrt/core"

// The long text: paragraphs of a few words each, broken at a fixed width.
const PARAGRAPHS = 60
const PARAGRAPH_WORDS = 10
const WORDS = ["alpha", "beta", "gamma", "delta", "epsilon", "zeta", "eta", "theta"]
const TEXT_WIDTH = 190
// The gap between the two columns of the side-by-side checks, px.
const COLUMN_GAP = 10
// The scroller's height, px: a part of the long text.
const SCROLLER_HEIGHT = 300
// The offsets the culled and the whole record are compared at, px.
const OFFSETS = [0, 437, 1210, 2000]
// How much cheaper an append is than the first frame: well past noise.
const APPEND_SHARE = 4
// The blocks of the column check, and the word the last one grows by.
const BLOCKS = 12
const GROW = " lo"
const GROW_STEPS = 24

function longText(paragraphs = PARAGRAPHS): string {
  let out: string[] = []
  for (let p = 0; p < paragraphs; p++) {
    let words: string[] = []
    for (let w = 0; w < PARAGRAPH_WORDS; w++) words.push(WORDS[(p + w) % WORDS.length]!)
    out.push(words.join(" "))
  }
  return out.join("\n")
}

type Worst = {
  linesBroken: number
  wordHits: number
  wordShapes: number
  paintOps: { glyphsPlaced: number }
}
function worst(app: { stats(o: { windowFrames: number }): Record<string, unknown> }): Worst {
  return (app.stats({ windowFrames: 1 }).window as { worst: Worst }).worst
}

test("an append breaks, shapes and places the last paragraph only", async (app) => {
  let [content, setContent] = createSignal(longText())
  await app.mount(() => (
    <view height={SCROLLER_HEIGHT} overflow="hidden">
      <text width={TEXT_WIDTH} label="stream">
        {content()}
      </text>
    </view>
  ))
  let first = worst(app)
  setContent(content() + " more words")
  await app.frame()
  let append = worst(app)
  expect(append.linesBroken).toBeGreaterThan(0)
  expect(append.linesBroken * APPEND_SHARE).toBeLessThan(first.linesBroken)
  expect((append.wordHits + append.wordShapes) * APPEND_SHARE).toBeLessThan(
    first.wordHits + first.wordShapes,
  )
  expect(append.paintOps.glyphsPlaced * APPEND_SHARE).toBeLessThan(first.paintOps.glyphsPlaced)
})

test("an appended text has the height and the pixels of a fresh one", async (app) => {
  let [content, setContent] = createSignal(longText(PARAGRAPHS / 4))
  let [fresh, setFresh] = createSignal("")
  await app.mount(() => (
    <view flexDirection="row" gap={COLUMN_GAP} alignItems="flex-start">
      <text width={TEXT_WIDTH} label="appended">
        {content()}
      </text>
      <text width={TEXT_WIDTH} label="fresh">
        {fresh()}
      </text>
    </view>
  ))
  for (let addition of [
    " one",
    " two three",
    "\nfour",
    " five six seven eight nine ten eleven twelve",
  ]) {
    setContent(content() + addition)
    await app.frame()
  }
  setFresh(content())
  await app.settle()
  let appended = app.find({ label: "appended" })
  let made = app.find({ label: "fresh" })
  expect(appended.box.height).toBe(made.box.height)
  expect(Array.from(appended.pixels().data)).toEqual(Array.from(made.pixels().data))
})

test("a culled text draws what its whole record draws, at every offset", async (app) => {
  let [offset, setOffset] = createSignal(0)
  let column = (boundary: boolean) => (
    <view width={TEXT_WIDTH} height={SCROLLER_HEIGHT} overflow="hidden" scrollY={offset()}>
      <view repaintBoundary={boundary}>
        <text width={TEXT_WIDTH}>{longText()}</text>
      </view>
    </view>
  )
  await app.mount(() => (
    <view flexDirection="row" gap={COLUMN_GAP} alignItems="flex-start">
      {column(false)}
      {column(true)}
    </view>
  ))
  for (let y of OFFSETS) {
    setOffset(y)
    await app.settle()
    let window = app.windowPixels()
    let half = (x0: number) => {
      let rows: number[] = []
      let scale = window.width / app.find({ kind: "window" }).box.width
      let w = Math.round(TEXT_WIDTH * scale)
      let h = Math.round(SCROLLER_HEIGHT * scale)
      let left = Math.round(x0 * scale)
      for (let row = 0; row < h; row++) {
        let start = (row * window.width + left) * 4
        rows.push(...window.data.subarray(start, start + w * 4))
      }
      return rows
    }
    expect(half(0)).toEqual(half(TEXT_WIDTH + COLUMN_GAP))
  }
})

test("a balanced text past balanceMaxLines keeps its greedy lines", async (app) => {
  let seven = "a b\nc d\ne f\ng h\ni j\nk l\nm n"
  await app.mount(() => (
    <view>
      <text textWrap="balance" label="default">
        {seven}
      </text>
      <text textWrap="balance" balanceMaxLines={8} label="eight">
        {seven}
      </text>
      <text textWrap="balance" balanceMaxLines={Infinity} label="unbounded">
        {seven}
      </text>
    </view>
  ))
  expect(app.find({ label: "default" }).record.balanced).toBe(false)
  expect(app.find({ label: "eight" }).record.balanced).toBe(true)
  expect(app.find({ label: "unbounded" }).record.balanced).toBe(true)
})

test("a column whose last block grows a line measures that block only", async (app) => {
  let [last, setLast] = createSignal("the last block")
  let blocks = Array.from({ length: BLOCKS - 1 }, (_, i) => `block ${i} of the column`)
  await app.mount(() => (
    <view width={TEXT_WIDTH} label="column">
      <For each={blocks}>{(block) => <text>{block}</text>}</For>
      <text>{last()}</text>
    </view>
  ))
  let grown: number[] = []
  let still: number[] = []
  for (let i = 0; i < GROW_STEPS; i++) {
    let before = app.find({ label: "column" }).box.height
    setLast(last() + GROW)
    await app.frame()
    let measured = (worst(app) as unknown as { measureCalls: number }).measureCalls
    if (app.find({ label: "column" }).box.height !== before) grown.push(measured)
    else still.push(measured)
  }
  expect(grown.length).toBeGreaterThan(0)
  expect(still.length).toBeGreaterThan(0)
  expect(Math.max(...grown)).toBeLessThanOrEqual(Math.max(...still))
})

// A refused line limit on a text is a TypeError naming the accepted values,
// on the host path an app takes.
for (let refused of [0, -2, 2.5]) {
  test(`balanceMaxLines={${refused}} on a text throws a TypeError`, async (app) => {
    let error = await app.mountFails(() => <text balanceMaxLines={refused}>words</text>)
    expect(error).toBeInstanceOf(TypeError)
    expect(error.message).toContain("balanceMaxLines must be a positive integer, Infinity, or null")
  })
}
