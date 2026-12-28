import { test, expect } from "@solidrt/test"
import type { TestApp } from "@solidrt/test"
import {
  createEffect,
  createMemo,
  createRoot,
  createSignal,
  createStore,
  Errored,
  flush,
  getBoundingBox,
  Loading,
  merge,
  omit,
  onBeforeRender,
  onCleanup,
  Show,
  untrack,
} from "@solidrt/core"
import type { Accessor, IndexRange, Scroll, Virtualizer, VirtualizerState } from "@solidrt/core"
import { VirtualList, type VirtualListProps } from "../src/index.ts"

const VIEW = 400
const WIDTH = 200
const COUNT = 10_000
const START_ROW = 1000
// What the 32-bit offsets and layout positions may differ by this far down, px.
const ROUNDING = 0.1
// A hole that shows, px: past a million px a position is off by more.
const GAP = 0.5

// Rows of 30 to 89 px, 59.5 in the mean.
let actual = (i: number) => 30 + ((i * 37) % 60)
/** Numbers from 0 to 1, the same ones for a seed. */
function random(seed: number) {
  let a = seed
  return () => {
    a = (a + 0x6d2b79f5) >>> 0
    let t = Math.imul(a ^ (a >>> 15), a | 1)
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61)
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296
  }
}
let numbers = (count: number, from = 0) => Array.from({ length: count }, (_, i) => from + i)

/** What a test reads of a list: its handles, and the painted rows. */
type Probe = { scroll: Scroll; list: Virtualizer; nodes: Map<number, { id: number }> }

type Frame = { offset: number; rows: Map<number, { at: number; size: number }>; stopped: number }

function frameOf(app: TestApp, { scroll, nodes }: Probe): Frame {
  let rows = new Map<number, { at: number; size: number }>()
  for (let [item, node] of nodes) {
    let box = getBoundingBox(node)
    if (box) rows.set(item, { at: box.y, size: box.height })
  }
  let { window } = app.stats({ windowFrames: 1 }) as { window: { postLayoutStopped: number } }
  return { offset: scroll.position().y, rows, stopped: window.postLayoutStopped }
}

/** The part of the viewport without a row, px. */
function blank({ rows }: Frame, view = VIEW): number {
  let covered = 0
  for (let { at, size } of rows.values()) {
    covered += Math.max(0, Math.min(view, at + size) - Math.max(0, at))
  }
  return view - covered
}

type Motion = {
  name: string
  run: (
    app: TestApp,
    probe: Probe,
    x: number,
    step: (count?: number) => Promise<void>,
  ) => Promise<void>
}

let pointer = (action: string, x: number, y: number) => ({ type: "pointer", action, x, y }) as const

let wheel = (deltaY: number): Motion => ({
  name: `a wheel burst of ${deltaY}`,
  run: async (app, _, x, step) => {
    for (let tick = 0; tick < 4; tick++) {
      await app.input([{ type: "wheel", x, y: 10, deltaX: 0, deltaY: deltaY / 4 }])
      await step(3)
    }
    await step(40)
  },
})
let finger = (name: string, from: number, to: number, release: "up" | "cancel"): Motion => ({
  name,
  run: async (app, _, x, step) => {
    for (let pass = 0; pass < (release === "up" ? 1 : 4); pass++) {
      let move = (to - from) / 10
      await app.input([pointer("down", x, from)])
      for (let i = 1; i <= 10; i++) {
        await app.input([pointer("move", x, from + i * move)])
        await step()
      }
      await app.input([pointer(release, x, to)])
      await step(release === "up" ? 120 : 1)
    }
  },
})
let jump = (y: number): Motion => ({
  name: `instant scrolls by ${y}`,
  run: async (_app, { scroll }, _x, step) => {
    for (let i = 0; i < 6; i++) {
      scroll.scrollBy({ y, behavior: "instant" })
      await step(2)
    }
  },
})
let glide = (y: number): Motion => ({
  name: `a smooth scroll by ${y}`,
  run: async (_app, { scroll }, _x, step) => {
    scroll.scrollBy({ y })
    await step(60)
  },
})

let motions = [
  wheel(700),
  wheel(-700),
  finger("a fling up", 330, 60, "up"),
  finger("a fling down", 60, 330, "up"),
  finger("a drag up", 380, 20, "cancel"),
  finger("a drag down", 20, 380, "cancel"),
  jump(350),
  jump(-350),
  jump(3000),
  jump(-3000),
  glide(1500),
  glide(-1500),
  glide(6000),
  glide(-6000),
]

// One list that knows the sizes ahead, and lists that find them out: by the
// mean, from a constant that is off, and from one between two pixels.
let estimates = [(i: number) => actual(i), undefined, 40, 41.37]

for (let { name, run } of motions) {
  test(
    `${name}: the rows move as with known sizes, and fill the viewport in every frame`,
    async (app) => {
      let probes = estimates.map(() => ({ nodes: new Map() }) as Probe)
      await app.mount(() => (
        <view flexDirection="row">
          {estimates.map((estimate, k) => (
            <VirtualList
              each={numbers(COUNT)}
              estimatedItemSize={estimate}
              scrollRef={(s) => (probes[k]!.scroll = s)}
              virtualizerRef={(v) => (probes[k]!.list = v)}
              layout={{ width: WIDTH, height: VIEW }}
            >
              {(item: number) => (
                <view
                  ref={(n: { id: number }) => void probes[k]!.nodes.set(item, n)}
                  height={actual(item)}
                />
              )}
            </VirtualList>
          ))}
        </view>
      ))
      let runs: Frame[][] = []
      for (let [k, probe] of probes.entries()) {
        await app.frame()
        probe.list.scrollToIndex(START_ROW, { align: "start", behavior: "instant" })
        await app.settle()
        let frames = [frameOf(app, probe)]
        await run(app, probe, k * WIDTH + 10, async (count = 1) => {
          for (let i = 0; i < count; i++) {
            await app.frame()
            frames.push(frameOf(app, probe))
          }
        })
        await app.settle()
        runs.push(frames)
      }
      let known = runs[0]!
      expect(known[0]!.offset === known.at(-1)!.offset).toBe(false)
      for (let [k, frames] of runs.entries()) {
        let of = `estimate ${k}`
        let compared = 0
        for (let f = 0; f < frames.length; f++) {
          let frame = frames[f]!
          expect({ of, f, blank: blank(frame) > ROUNDING }).toEqual({ of, f, blank: false })
          expect({ of, f, stopped: frame.stopped }).toEqual({ of, f, stopped: 0 })
          if (f === 0) continue
          let motion = known[f - 1]!.offset - known[f]!.offset
          for (let [item, { at, size }] of frame.rows) {
            let before = frames[f - 1]!.rows.get(item)
            if (!before || before.at + size <= 0 || before.at >= VIEW) continue
            if (at + size <= 0 || at >= VIEW) continue
            compared++
            let off = Math.abs(at - before.at - motion)
            if (off > ROUNDING)
              expect({ of, f, item, at, from: before.at, motion }).toBe("in place")
          }
        }
        expect({ of, compared: compared > 0 || name.includes("3000") }).toEqual({
          of,
          compared: true,
        })
      }
    },
    { size: [WIDTH * estimates.length, VIEW] },
  )
}

type ListOptions = Partial<VirtualListProps<number>> & {
  items: () => readonly number[]
  /** The size of a row's content, along the axis. */
  size?: (item: number) => number
}

type ListProbe = Probe & { mounted: number[]; gone: number[] }

/** A list of numbers in a 400 px view, with the rows it mounted and let go. */
function NumberList(options: ListOptions & { probe: ListProbe }) {
  let { items, size = actual, probe } = untrack(() => ({ ...options }))
  let props = omit(options, "items", "size", "probe")
  return (
    <VirtualList
      layout={{ width: WIDTH, height: VIEW }}
      {...(props as object)}
      each={items()}
      scrollRef={(s) => (probe.scroll = s)}
      virtualizerRef={(v) => (probe.list = v)}
    >
      {(row: number | Accessor<number>) => {
        let item = typeof row === "function" ? untrack(row) : row
        let node: { id: number }
        probe.mounted.push(item)
        onCleanup(() => {
          probe.gone.push(item)
          // The next row of the item can be there already.
          if (probe.nodes.get(item) === node) probe.nodes.delete(item)
        })
        let extent = () => (props.horizontal ? { width: size(item) } : { height: size(item) })
        return (
          <view
            ref={(n: { id: number }) => void probe.nodes.set(item, (node = n))}
            flexShrink={0}
            {...extent()}
          />
        )
      }}
    </VirtualList>
  )
}

/** Lists side by side, the second one from x = WIDTH. */
async function mountLists(app: TestApp, lists: ListOptions[]) {
  let probes = lists.map(
    () => ({ nodes: new Map(), mounted: [], gone: [] }) as unknown as ListProbe,
  )
  await app.mount(() => (
    <view flexDirection="row">
      {lists.map((options, k) => (
        <view label={`list ${k}`}>{NumberList(merge(options, { probe: probes[k]! }))}</view>
      ))}
    </view>
  ))
  await app.settle()
  return probes
}

let mountList = async (app: TestApp, options: ListOptions) => (await mountLists(app, [options]))[0]!

/** Runs `frames` frames, and expects each to be full and within the rounds. */
async function steps(app: TestApp, probe: Probe, frames: number, view = VIEW): Promise<Frame[]> {
  let out: Frame[] = []
  for (let f = 0; f < frames; f++) {
    await app.frame()
    let frame = frameOf(app, probe)
    out.push(frame)
    expect({ f, blank: blank(frame, view) > GAP, stopped: frame.stopped }).toEqual({
      f,
      blank: false,
      stopped: 0,
    })
  }
  return out
}

let placeOf = ({ nodes }: Probe, item: number) => getBoundingBox(nodes.get(item)!)!.y

test("10,000 rows mount as many nodes as 100 do, and the keys are read once", async (app) => {
  let keys = 0
  let keyed = ((item: number) => (keys++, item)) as never
  let [few, many] = await mountLists(app, [
    { items: () => numbers(100) },
    { items: () => numbers(COUNT), keyed },
  ])
  let nodes = (k: number) => app.find({ label: `list ${k}` }).findAll({ kind: "view" }).length
  expect(nodes(1)).toBe(nodes(0))
  expect(many!.mounted.length).toBe(few!.mounted.length)
  expect(many!.mounted.length < 25).toBe(true)
  expect(keys).toBe(COUNT)
  expect(Math.abs(many!.list.size() / COUNT - 59.5) < 10).toBe(true)
  many!.scroll.scrollBy({ y: 5000 })
  await app.settle()
  expect(keys).toBe(COUNT)
})

let aligns = ["start", "center", "end", "nearest"] as const

// Heights that are nothing like the mean of the list: the least a window can be
// planned with.
let scattered = (i: number) => {
  let x = Math.imul(i ^ 0x9e37, 0x85ebca6b)
  return ((x ^ (x >>> 15)) >>> 0) / 2 ** 32
}
let kinds: Record<string, (i: number) => number> = {
  "rows of 30 to 89 px": actual,
  "rows of 10 to 300 px": (i) => 10 + 290 * scattered(i),
  "sections of short and of tall rows": (i) => (Math.floor(i / 40) % 2 ? 200 : 20),
}
for (let [kind, size] of Object.entries(kinds)) {
  test(`${kind}: jumps far and near fill the viewport in their first frame`, async (app) => {
    let probe = await mountList(app, { items: () => numbers(COUNT), size })
    let { list, scroll } = probe
    for (let i = 0; i < 100; i++) {
      list.scrollToIndex((i * 3571) % COUNT, { align: aligns[i % 4], behavior: "instant" })
      await steps(app, probe, 2)
      // What the rounds left of the overscan, the next frame mounts.
      let { start, end } = list.mounted()
      let { y } = scroll.offset()
      let last = list.rowBox(end - 1)
      expect(start === 0 || list.rowBox(start).start <= y - 125).toBe(true)
      expect(end === COUNT || last.start + last.size >= y + VIEW + 125).toBe(true)
    }
    for (let i = 0; i < 100; i++) {
      scroll.scrollTo({ y: scattered(i) * list.size(), behavior: "instant" })
      await steps(app, probe, 2)
    }
    // The last row cannot reach the start of the view: the end of the list stops
    // the scroll, at a place that the table has only up to a rounding.
    for (let i = 0; i < 20; i++) {
      list.scrollToIndex(5000 + i * 100, { behavior: "instant" })
      await steps(app, probe, 2)
      list.scrollToIndex(COUNT - 1, { align: "start", behavior: "instant" })
      await steps(app, probe, 2)
      expect(scroll.range().y - scroll.offset().y < ROUNDING).toBe(true)
    }
    for (let i = 0; i < 20; i++) {
      scroll.scrollTo({ y: i % 2 ? 0 : Infinity, behavior: "instant" })
      await steps(app, probe, 2)
      // The end is the end once the rows there have their sizes, too.
      if (i % 2 === 0) expect(scroll.range().y - scroll.offset().y < ROUNDING).toBe(true)
      scroll.scrollBy({ y: (scattered(i) - 0.5) * 20_000 })
      await steps(app, probe, 30)
    }
  })
}

for (let estimate of [undefined, 41.37, 90]) {
  test(`scrollToIndex lands on the row, estimate ${estimate}`, async (app) => {
    let probe = await mountList(app, { items: () => numbers(COUNT), estimatedItemSize: estimate })
    let { list } = probe
    for (let behavior of ["instant", "smooth"] as const) {
      for (let align of aligns) {
        for (let index of [9000, 9003, 40, 5000, 0, COUNT - 1]) {
          let above = list.visible().start > index
          list.scrollToIndex(index, { align, behavior })
          await app.settle()
          let room = VIEW - actual(index)
          let edge = align === "nearest" ? (above ? "start" : "end") : align
          if (index === 0) edge = "start"
          if (index === COUNT - 1) edge = "end"
          let at = edge === "start" ? 0 : edge === "end" ? room : room / 2
          let place = placeOf(probe, index)
          let off = Math.abs(place - at)
          // 9003 is in view already for one of the alignments.
          if (align === "nearest" && index === 9003) off = place >= 0 && place <= room ? 0 : off
          expect({ behavior, align, index, off: off > 0.5 ? off : 0 }).toEqual({
            behavior,
            align,
            index,
            off: 0,
          })
          expect(list.rowBox(index).measured).toBe(true)
        }
      }
    }
  })
}

test("a jump to the start of a row at a fractional estimate has that row first", async (app) => {
  let probe = await mountList(app, { items: () => numbers(COUNT), estimatedItemSize: 41.37 })
  for (let index of [1000, 1777, 4321, 8000]) {
    probe.scroll.scrollTo({ y: probe.list.rowBox(index).start, behavior: "instant" })
    await app.frame()
    expect({ index, at: placeOf(probe, index) }).toEqual({ index, at: 0 })
    expect(probe.list.visible().start).toBe(index)
  }
})

test("scrollToIndex during a fling glides to the row as it does at rest", async (app) => {
  let probe = await mountList(app, { items: () => numbers(COUNT) })
  let glide = async (index: number) => {
    probe.list.scrollToIndex(index, { align: "start", behavior: "smooth" })
    let there = () => probe.nodes.has(index) && Math.abs(placeOf(probe, index)) < 0.5
    let frames = 0
    for (; !there() && frames < 1000; frames++) await app.frame()
    return frames
  }
  await glide(1000)
  let atRest = await glide(900)
  await app.input([pointer("down", 10, 330)])
  for (let y = 300; y >= 60; y -= 60) {
    await app.input([pointer("move", 10, y)])
    await app.frame()
  }
  await app.input([pointer("up", 10, 60)])
  await app.frame(5)
  expect(probe.scroll.offset().y - probe.scroll.position().y > VIEW).toBe(true)
  expect((await glide(800)) < 1.5 * atRest).toBe(true)
})

test("a wheel takes over from scrollToIndex, and a later change of the data does not", async (app) => {
  let [items, setItems] = createSignal(numbers(COUNT))
  let probe = await mountList(app, { items })
  probe.list.scrollToIndex(500, { align: "start" })
  await app.frame(5)
  await app.input([{ type: "wheel", x: 10, y: 10, deltaX: 0, deltaY: 100 }])
  await app.settle()
  expect(placeOf(probe, probe.list.visible().start) < 0 || probe.list.visible().start !== 500).toBe(
    true,
  )

  probe.list.scrollToIndex(2000, { align: "start" })
  await app.frame(5)
  setItems(numbers(COUNT + 50, -50))
  await app.settle()
  expect(Math.abs(placeOf(probe, 2000)) < 0.5).toBe(true)

  // Arrived: what comes in afterwards moves nothing.
  setItems(numbers(COUNT + 100, -100))
  await app.settle()
  expect(Math.abs(placeOf(probe, 2000)) < 0.5).toBe(true)
  probe.scroll.scrollBy({ y: 300, behavior: "instant" })
  await app.settle()
  setItems(numbers(COUNT + 150, -150))
  await app.settle()
  expect(
    Math.abs(placeOf(probe, 2001) - (actual(2000) - 300)) < 0.5 || !probe.nodes.has(2001),
  ).toBe(true)
})

test("a scrollToIndex that is over holds nothing in place", async (app) => {
  let [extra, setExtra] = createSignal(0)
  let probe = await mountList(app, {
    items: () => numbers(1000),
    size: (item) => actual(item) + (item === 505 || item === 503 ? extra() : 0),
  })
  let grow = async () => {
    let first = probe.list.visible().start
    let at = placeOf(probe, first)
    setExtra(extra() + 30)
    await app.settle()
    expect(Math.abs(placeOf(probe, first) - at) < ROUNDING).toBe(true)
  }
  probe.list.scrollToIndex(505, { align: "end", behavior: "instant" })
  await app.settle()
  await grow()
  // Again, for a row that is in its place already.
  probe.list.scrollToIndex(503, { align: "nearest", behavior: "instant" })
  await app.settle()
  await grow()
})

for (let known of [false, true]) {
  test(`scrollToIndex in the step that adds the row goes to the new row, sizes known: ${known}`, async (app) => {
    let [items, setItems] = createSignal(numbers(50))
    let probe = await mountList(app, { items, itemSize: known ? actual : undefined })
    setItems(numbers(120))
    probe.list.scrollToIndex(119, { align: "end", behavior: "instant" })
    await app.settle()
    let { y } = getBoundingBox(probe.nodes.get(119) ?? { id: -1 }) ?? { y: NaN }
    expect(Math.abs(y - (VIEW - actual(119))) < 0.5).toBe(true)
  })
}

for (let known of [false, true]) {
  for (let behavior of ["instant", "smooth"] as const) {
    test(`a list at its end follows each row that is appended, sizes known: ${known}, ${behavior}`, async (app) => {
      let [items, setItems] = createSignal(numbers(300))
      let probe = await mountList(app, { items, itemSize: known ? actual : undefined })
      probe.list.scrollToIndex(299, { align: "end", behavior: "instant" })
      await app.settle()
      for (let last = 300; last < 306; last++) {
        setItems((now) => [...now, last])
        probe.list.scrollToIndex(last, { align: "end", behavior })
        if (behavior === "smooth") await app.settle()
        else await app.frame()
        expect(Math.abs(placeOf(probe, last) - (VIEW - actual(last))) < GAP).toBe(true)
      }
    })
  }
}

for (let wait of ["for a height", "for its first rows"]) {
  test(`scrollToIndex on a list that still waits ${wait} lands on its row`, async (app) => {
    let hidden = wait === "for a height"
    let [height, setHeight] = createSignal(hidden ? 0 : VIEW)
    let late = createRoot(() =>
      createMemo(async () => {
        if (!hidden) await new Promise((done) => setTimeout(done, 100, undefined))
        return 0
      }),
    )
    let nodes = new Map<number, { id: number }>()
    let list!: Virtualizer
    await app.mount(() => (
      <Loading fallback={<view height={10} />}>
        <VirtualList
          each={numbers(600)}
          virtualizerRef={(made: Virtualizer) => (list = made)}
          layout={{ width: WIDTH, height: height() }}
        >
          {(item: number) => (
            <view
              ref={(node: { id: number }) => void nodes.set(item, node)}
              height={actual(item) + late()}
            />
          )}
        </VirtualList>
      </Loading>
    ))
    await app.frame(3)
    list.scrollToIndex(300, { align: "start", behavior: "instant" })
    await app.frame(3)
    setHeight(VIEW)
    await app.advance(200)
    await app.settle()
    expect(getBoundingBox(nodes.get(300) ?? { id: -1 })?.y).toBe(0)
  })
}

test("scrollToIndex to a row in view asks nothing of a later scroll", async (app) => {
  let probe = await mountList(app, { items: () => numbers(1000) })
  probe.list.scrollToIndex(500, { align: "start", behavior: "instant" })
  await app.settle()
  let { y } = probe.scroll.offset()
  probe.list.scrollToIndex(501)
  await app.settle()
  probe.scroll.scrollBy({ y: 2000, behavior: "instant" })
  await app.settle()
  expect(probe.scroll.offset().y > y + 1500).toBe(true)
})

test("scrollToIndex to a row that is removed on the way ends where it was going", async (app) => {
  let [items, setItems] = createSignal(numbers(1000))
  let probe = await mountList(app, { items, itemSize: 40 })
  probe.list.scrollToIndex(500, { align: "start", behavior: "instant" })
  await app.settle()
  probe.list.scrollToIndex(600, { align: "start", behavior: "smooth" })
  await app.frame(5)
  setItems((now) => now.filter((item) => item !== 600))
  await app.settle()
  expect(placeOf(probe, 601)).toBe(0)
})

// ---- Changes of the data ----

let changes: Record<string, (items: number[]) => number[]> = {
  "an insert above": (items) => [...numbers(7, -100), ...items],
  "an insert just above the first row in view": (items) => {
    let at = items.indexOf(500)
    return [...items.slice(0, at), -1, -2, -3, ...items.slice(at)]
  },
  "a removal above": (items) => items.filter((item) => item >= 498 || item % 3 > 0),
  "a move from above to the end": (items) => [...items.slice(20), ...items.slice(0, 20)],
}
let during: Record<string, (app: TestApp, x: number) => Promise<void>> = {
  "at rest": async () => {},
  "in a wheel spring": (app, x) => app.input([{ type: "wheel", x, y: 10, deltaX: 0, deltaY: 200 }]),
  "in a fling": async (app, x) => {
    await app.input([pointer("down", x, 300)])
    for (let y = 280; y >= 200; y -= 20) {
      await app.input([pointer("move", x, y)])
      await app.frame()
    }
    await app.input([pointer("up", x, 200)])
  },
}
for (let [change, apply] of Object.entries(changes)) {
  for (let [when, start] of Object.entries(during)) {
    test(`${change} ${when} leaves the rows in place, their nodes too`, async (app) => {
      let runs: Frame[][] = []
      let [items, setItems] = createSignal(numbers(1000))
      let probes = await mountLists(app, [{ items: () => numbers(1000) }, { items }])
      for (let [k, probe] of probes.entries()) {
        probe.list.scrollToIndex(500, { align: "start", behavior: "instant" })
        await app.settle()
        await start(app, k * WIDTH + 10)
        await app.frame(3)
        let inView = [...probe.nodes.keys()].filter((item) => {
          let at = placeOf(probe, item)
          return at + actual(item) > 0 && at < VIEW
        })
        let gone = probe.gone.length
        if (k === 1) setItems(apply(items()))
        let frames = await steps(app, probe, 1)
        expect(probe.gone.slice(gone).filter((item) => inView.includes(item))).toEqual([])
        frames.push(...(await steps(app, probe, 60)))
        runs.push(frames)
      }
      let [still, moved] = runs as [Frame[], Frame[]]
      let compared = 0
      for (let f = 0; f < still.length; f++) {
        for (let [item, { at, size }] of still[f]!.rows) {
          if (at + size <= 0 || at >= VIEW) continue
          let now = moved[f]!.rows.get(item)
          if (!now) continue
          compared++
          if (Math.abs(now.at - at) > ROUNDING)
            expect({ f, item, at: now.at, was: at }).toBe("in place")
        }
      }
      expect(compared > 200).toBe(true)
    })
  }
}

for (let how of ["by its key", "by its index"]) {
  test(`a row ${how} never sees the item of another row, nor none`, async (app) => {
    type Item = { id: number; name: string }
    let itemsOf = (ids: number[]): Item[] => ids.map((id) => ({ id, name: `name ${id}` }))
    let [items, setItems] = createSignal(itemsOf(numbers(12)))
    let seen: string[] = []
    let byKey = how === "by its key"
    let row = (item: Accessor<Item>) => {
      let { id } = untrack(item)
      let name = () => {
        let now = item() as Item | undefined
        if (!now || (byKey && now.id !== id)) seen.push(`row ${id} saw ${now?.name}`)
        return now?.name
      }
      return <text>{name()}</text>
    }
    await app.mount(() => (
      <VirtualList
        {...((byKey ? { keyed: (item: Item) => item.id } : { keyed: false }) as object)}
        each={items()}
        layout={{ width: WIDTH, height: VIEW }}
      >
        {row as never}
      </VirtualList>
    ))
    await app.settle()
    for (let ids of [numbers(8), numbers(12, -4), numbers(3), [5, 1, 0]]) {
      setItems(itemsOf(ids))
      await app.settle()
    }
    expect(app.find({ text: "name 5" }).exists).toBe(true)
    expect(seen).toEqual([])
  })
}

test("the rows in view removed: what follows takes their place", async (app) => {
  let [items, setItems] = createSignal(numbers(1000))
  let probe = await mountList(app, { items })
  probe.list.scrollToIndex(500, { align: "start", behavior: "instant" })
  await app.settle()
  setItems(items().filter((item) => item < 500 || item >= 520))
  await steps(app, probe, 5)
  expect(Math.abs(placeOf(probe, 520)) < ROUNDING).toBe(true)
})

for (let estimate of [undefined, 40, 150]) {
  test(`the last rows removed again and again, estimate ${estimate}: the view is full in every frame`, async (app) => {
    let [items, setItems] = createSignal(numbers(1000))
    // Every fifth row fills most of the view: what comes in ahead is another
    // size than its estimate by far.
    let size = (item: number) => (item % 5 === 0 ? 350 : actual(item) / 2)
    let probe = await mountList(app, { items, size, estimatedItemSize: estimate })
    probe.scroll.scrollTo({ y: 1e7, behavior: "instant" })
    await app.settle()
    for (let count = 997; count > 900; count -= 3) {
      setItems(numbers(count))
      await steps(app, probe, 2)
      await app.settle()
      let end = placeOf(probe, count - 1) + size(count - 1)
      expect({ count, atEnd: Math.abs(end - VIEW) < 0.5 }).toEqual({ count, atEnd: true })
    }
  })
}

test("rows removed ahead of the view in the step of a scroll: they move by the scroll", async (app) => {
  let [items, setItems] = createSignal(numbers(1000))
  let probe = await mountList(app, { items })
  probe.list.scrollToIndex(500, { align: "start", behavior: "instant" })
  await app.settle()
  setItems(items().filter((item) => item < 497 || item >= 500))
  probe.scroll.scrollBy({ y: -100, behavior: "instant" })
  await steps(app, probe, 1)
  expect(Math.abs(placeOf(probe, 500) - 100) < ROUNDING).toBe(true)
})

test("another `keyed` mounts the rows again, in the form that it asks for", async (app) => {
  let [items, setItems] = createSignal(numbers(1000))
  let [keyed, setKeyed] = createSignal<false | undefined>(undefined)
  let probe = await mountList(app, {
    items,
    size: () => 40,
    get keyed() {
      return keyed()
    },
  } as ListOptions)
  probe.scroll.scrollTo({ y: 4000, behavior: "instant" })
  await app.settle()
  let there = probe.nodes.size
  let count = probe.mounted.length
  setKeyed(false)
  await steps(app, probe, 2)
  expect(probe.mounted.length - count >= there).toBe(true)
  expect(probe.scroll.offset().y).toBe(4000)
  // By its index: an insert ahead moves the items through the rows.
  count = probe.mounted.length
  setItems([-1, ...items()])
  await steps(app, probe, 2)
  expect(probe.mounted.length - count <= 1).toBe(true)
  expect(probe.scroll.offset().y).toBe(4000)
})

for (let boundary of [true, false]) {
  test(`rows inserted ahead while the first rows wait, ${boundary ? "in" : "without"} a <Loading>`, async (app) => {
    let [items, setItems] = createSignal(numbers(600))
    let late = createRoot(() =>
      createMemo(async () => {
        await new Promise((done) => setTimeout(done, 100, undefined))
        return 0
      }),
    )
    let nodes = new Map<number, { id: number }>()
    let list = () => (
      <VirtualList each={items()} layout={{ width: WIDTH, height: VIEW }}>
        {(item: number) => (
          <view
            ref={(node: { id: number }) => void nodes.set(item, node)}
            height={actual(Math.abs(item)) + late()}
          />
        )}
      </VirtualList>
    )
    await app.mount(() =>
      boundary ? <Loading fallback={<view height={10} />}>{list()}</Loading> : list(),
    )
    await app.frame(3)
    setItems((now) => [...numbers(5, -5), ...now])
    await app.advance(200)
    await app.settle()
    let y = 0
    for (let item of [-5, -4, -3, -2, -1, 0]) {
      expect(getBoundingBox(nodes.get(item) ?? { id: -1 })?.y).toBe(y)
      y += actual(Math.abs(item))
    }
  })
}

test("data written behind the step of the list is in the same frame", async (app) => {
  let [items, setItems] = createSignal([0, 1])
  let probe = { nodes: new Map(), mounted: [], gone: [] } as unknown as ListProbe
  let more = false
  await app.mount(() => {
    let list = NumberList({ items, probe })
    onBeforeRender(() => {
      if (more) setItems([0, 1, 2])
      more = false
    })
    return list
  })
  await app.settle()
  more = true
  await app.frame()
  expect(getBoundingBox(probe.nodes.get(2) ?? { id: -1 })?.y).toBe(actual(0) + actual(1))
})

test("the last rows removed at the end: the view is full in every frame", async (app) => {
  let [items, setItems] = createSignal(numbers(1000))
  let probe = await mountList(app, { items })
  probe.list.scrollToIndex(999, { behavior: "instant" })
  await app.settle()
  setItems(numbers(950))
  await steps(app, probe, 60)
  expect(Math.abs(placeOf(probe, 949) - (VIEW - actual(949))) < 0.5).toBe(true)
})

test("other data of the same length: the rows are the new ones, the offset stays", async (app) => {
  let [items, setItems] = createSignal(numbers(1000))
  let probe = await mountList(app, { items })
  probe.scroll.scrollTo({ y: 3000, behavior: "instant" })
  await app.settle()
  let offset = probe.scroll.offset().y
  setItems(numbers(1000, 5000))
  flush()
  let { y } = probe.scroll.offset()
  await steps(app, probe, 5)
  expect([...probe.nodes.keys()].every((item) => item >= 5000)).toBe(true)
  expect(y).toBe(offset)
})

test("an empty list shows the fallback, and fills", async (app) => {
  let [items, setItems] = createSignal<number[]>([])
  let probe = { nodes: new Map() } as Probe
  await app.mount(() => (
    <VirtualList
      each={items()}
      fallback={<view label="nothing" height={20} />}
      scrollRef={(s) => (probe.scroll = s)}
      virtualizerRef={(v) => (probe.list = v)}
      layout={{ width: WIDTH, height: VIEW }}
    >
      {(item: number) => (
        <view
          ref={(n: { id: number }) => void probe.nodes.set(item, n)}
          height={actual(item)}
          label={`row ${item}`}
        />
      )}
    </VirtualList>
  ))
  await app.settle()
  expect(app.find({ label: "nothing" }).exists).toBe(true)
  expect(probe.list.rows()).toEqual([])
  expect(probe.list.size()).toBe(0)
  probe.list.scrollToIndex(3)
  await app.settle()
  setItems(numbers(1000))
  await steps(app, probe, 3)
  expect(app.find({ label: "nothing" }).exists).toBe(false)
  expect(probe.scroll.offset().y).toBe(0)
  setItems([])
  await app.settle()
  expect(app.find({ label: "nothing" }).exists).toBe(true)
  expect(app.find({ label: "row 0" }).exists).toBe(false)

  setItems([0, 1])
  await app.settle()
  expect(app.find({ label: "nothing" }).exists).toBe(false)

  // Emptied and filled again before a frame: the list does not go to the end.
  setItems(numbers(1000))
  await app.settle()
  probe.scroll.scrollTo({ y: 500, behavior: "instant" })
  await app.settle()
  setItems([])
  flush()
  setItems(numbers(1000, 5000))
  await steps(app, probe, 3)
  expect(probe.list.visible().start < 20).toBe(true)
})

test("rows that share a key are each there, with the size of their own", async (app) => {
  let [items, setItems] = createSignal(numbers(300))
  let probe = { nodes: new Map() } as Probe
  await app.mount(() => (
    <VirtualList
      each={items()}
      keyed={(item) => item % 5}
      virtualizerRef={(v) => (probe.list = v)}
      layout={{ width: WIDTH, height: VIEW }}
    >
      {(item) => <view label={`row ${item()}`} height={actual(item())} />}
    </VirtualList>
  ))
  await app.settle()
  let check = () => {
    let { start, end } = probe.list.mounted()
    let from = app.find({ label: `row ${items()[start]}` }).box.y
    for (let index = start; index < end; index++) {
      let item = items()[index]!
      let rows = app.findAll({ label: `row ${item}` })
      let { size, measured } = probe.list.rowBox(index)
      expect({ index, count: rows.length, at: Math.round(rows[0]!.box.y), size, measured }).toEqual(
        {
          index,
          count: 1,
          at: Math.round(from),
          size: actual(item),
          measured: true,
        },
      )
      from += size
    }
  }
  check()
  probe.list.scrollToIndex(200, { align: "start", behavior: "instant" })
  await app.settle()
  check()
  setItems([1002, 1007, ...items()])
  await app.settle()
  check()
  probe.list.scrollToIndex(0, { behavior: "instant" })
  await app.settle()
  check()
  expect(app.find({ label: "row 1002" }).box.y).toBe(0)
})

test("a store as data: rows follow an insert, a replaced item and a removal in place", async (app) => {
  type Item = { id: number; name: string }
  let [state, setState] = createStore({
    items: numbers(1000).map((id): Item => ({ id, name: `name ${id}` })),
  })
  let made: number[] = []
  let list!: Virtualizer
  let scroll!: Scroll
  await app.mount(() => (
    <VirtualList
      each={state.items}
      keyed={(item) => item.id}
      scrollRef={(s) => (scroll = s)}
      virtualizerRef={(v) => (list = v)}
      layout={{ width: WIDTH, height: VIEW }}
    >
      {(item, index) => {
        made.push(untrack(() => item().id))
        return <text height={40}>{`${index()} ${item().name}`}</text>
      }}
    </VirtualList>
  ))
  await app.settle()
  let shown = () => app.findAll({ kind: "text" }).map((t) => t.text)
  let first = made.length
  setState((s) => {
    s.items[2]!.name = "renamed"
  })
  await app.settle()
  expect(shown()[2]).toBe("2 renamed")
  setState((s) => {
    s.items.splice(3, 1)
  })
  await app.settle()
  expect(shown().slice(0, 5)).toEqual(["0 name 0", "1 name 1", "2 renamed", "3 name 4", "4 name 5"])
  setState((s) => {
    s.items[1] = { id: 1, name: "another" }
  })
  await app.settle()
  expect(shown()[1]).toBe("1 another")
  // Only the row that came into the window at the end was made.
  expect(made.length - first <= 1).toBe(true)
  scroll.scrollTo({ y: 0 })
  setState((s) => {
    s.items.unshift({ id: -1, name: "first" })
  })
  await app.settle()
  expect(list.rowBox(1).start).toBe(scroll.offset().y)
})

test("keyed={false}: a row belongs to its index, and nothing shifts", async (app) => {
  let [items, setItems] = createSignal(numbers(1000))
  let made = 0
  let scroll!: Scroll
  await app.mount(() => (
    <VirtualList
      each={items()}
      keyed={false}
      scrollRef={(s) => (scroll = s)}
      layout={{ width: WIDTH, height: VIEW }}
    >
      {(item, index) => (made++, (<text height={40}>{`${index}: ${item()}`}</text>))}
    </VirtualList>
  ))
  await app.settle()
  scroll.scrollTo({ y: 4000, behavior: "instant" })
  await app.settle()
  let before = made
  let { y } = scroll.offset()
  setItems([-1, ...items()])
  await app.settle()
  let shown = app.findAll({ kind: "text" }).map((t) => t.text)
  expect(shown.includes("100: 99")).toBe(true)
  expect(made).toBe(before)
  expect(scroll.offset().y).toBe(y)
})

test("horizontal: the rows move as with known sizes", async (app) => {
  let probes = await mountLists(app, [
    { items: () => numbers(1000), horizontal: true, estimatedItemSize: actual },
    { items: () => numbers(1000), horizontal: true },
  ])
  let runs: { x: number; rows: Map<number, number> }[][] = []
  for (let [k, { list, nodes, scroll }] of probes.entries()) {
    list.scrollToIndex(500, { align: "start", behavior: "instant" })
    await app.settle()
    let run: (typeof runs)[0] = []
    await app.input([{ type: "wheel", x: k * WIDTH + 10, y: 10, deltaX: 0, deltaY: -900 }])
    for (let f = 0; f < 50; f++) {
      await app.frame()
      let rows = new Map<number, number>()
      let covered = 0
      for (let [item, node] of nodes) {
        let { x, width, height } = getBoundingBox(node)!
        x -= k * WIDTH
        covered += Math.max(0, Math.min(WIDTH, x + width) - Math.max(0, x))
        rows.set(item, x)
        expect(height).toBe(VIEW)
      }
      expect(covered > WIDTH - ROUNDING).toBe(true)
      run.push({ x: scroll.position().x, rows })
    }
    runs.push(run)
  }
  let compared = 0
  for (let f = 0; f < runs[0]!.length; f++) {
    for (let [item, x] of runs[0]![f]!.rows) {
      let other = runs[1]![f]!.rows.get(item)
      if (other === undefined || x > WIDTH || x < -actual(item)) continue
      compared++
      expect(Math.abs(other - x) < ROUNDING).toBe(true)
    }
  }
  expect(compared > 100).toBe(true)
})

test("a list in a row of a list is mounted and measured with it", async (app) => {
  let outer!: Virtualizer
  await app.mount(() => (
    <VirtualList
      each={numbers(200)}
      virtualizerRef={(v) => (outer = v)}
      layout={{ width: WIDTH, height: VIEW }}
    >
      {(row: number) => (
        <VirtualList each={numbers(500)} horizontal layout={{ height: 60 + (row % 3) * 10 }}>
          {(cell: number) => <view width={actual(cell)} label={`${row}/${cell}`} />}
        </VirtualList>
      )}
    </VirtualList>
  ))
  await app.settle()
  expect(app.find({ label: "0/0" }).exists).toBe(true)
  expect(outer.rowBox(1)).toEqual({ start: 60, size: 70, measured: true })
  await app.input([{ type: "wheel", x: 10, y: 10, deltaX: 0, deltaY: 600 }])
  await app.settle()
  let { start } = outer.visible()
  let y = outer.rowBox(start + 1).start - 600 + 5
  await app.input([{ type: "wheel", x: 10, y, deltaX: 400, deltaY: 0 }])
  await app.settle()
  let box = app.find({ label: `${start + 1}/8` }).box
  expect(box.x >= -100 && box.x < WIDTH).toBe(true)
})

test("rows without a height do not mount the whole list", async (app) => {
  let probe = await mountList(app, {
    items: () => numbers(COUNT),
    size: (item) => (item < 50 ? 40 : 0),
  })
  let inMounted = () => {
    let { list } = probe
    let [seen, there] = [list.visible(), list.mounted()]
    expect({ seen, there, ok: seen.start >= there.start && seen.end <= there.end }).toEqual({
      seen,
      there,
      ok: true,
    })
  }
  // Five rows that show, and rows of no size as far as the list mounts them.
  probe.list.scrollToIndex(45, { align: "start", behavior: "instant" })
  for (let i = 0; i < 10; i++) {
    await app.frame()
    inMounted()
  }
  await app.settle()
  inMounted()
  expect(probe.nodes.size <= VIEW + 2 * 250 + 1).toBe(true)
  probe.scroll.scrollTo({ y: 0, behavior: "instant" })
  await app.settle()
  expect(placeOf(probe, 0)).toBe(0)
})

// ---- What a frame costs ----

/** The post-layout rounds of the last frame. */
let roundsOf = (app: TestApp) =>
  (app.stats({ windowFrames: 1 }) as { window: { postLayoutRoundsMax: number } }).window
    .postLayoutRoundsMax

/** Holds a finger at `from`, and gives a step that moves it by `by`. */
async function drag(app: TestApp, from: number) {
  let y = from
  await app.input([pointer("down", 10, y)])
  await app.frame()
  return async (by: number) => {
    y += by
    await app.input([pointer("move", 10, y)])
  }
}

test("a drag that brings a row in at the end lays the frame out once, whatever the row measures", async (app) => {
  let probe = await mountList(app, { items: () => numbers(COUNT) })
  probe.list.scrollToIndex(START_ROW, { align: "start", behavior: "instant" })
  await app.settle()
  let move = await drag(app, 380)
  // The first steps fill the window that the jump left short.
  for (let i = 0; i < 5; i++) await move(-12)
  let came = 0
  for (let i = 0; i < 25; i++) {
    let mounted = probe.mounted.length
    await move(-12)
    came += probe.mounted.length - mounted
    expect({ i, rounds: roundsOf(app) }).toEqual({ i, rounds: 1 })
    expect(probe.mounted.length - mounted <= 1).toBe(true)
  }
  expect(came > 3).toBe(true)
})

test("a list that shows its size is laid out once in a frame of a drag, and shows the size of now", async (app) => {
  let probe = { nodes: new Map(), mounted: [], gone: [] } as unknown as ListProbe
  let [handle, setHandle] = createSignal<Virtualizer>()
  await app.mount(() => (
    <view>
      <NumberList
        items={() => numbers(COUNT)}
        probe={probe}
        header={<view height={10} ref={() => void setHandle(() => probe.list)} />}
      />
      <text label="size">{`${handle()?.size()}`}</text>
    </view>
  ))
  await app.settle()
  let move = await drag(app, 380)
  for (let i = 0; i < 5; i++) await move(-12)
  for (let i = 0; i < 25; i++) {
    await move(-12)
    expect({ i, rounds: roundsOf(app) }).toEqual({ i, rounds: 1 })
  }
  await app.settle()
  expect(app.find({ text: `${probe.list.size()}` }).exists).toBe(true)
})

test("a list that moves fast mounts what the viewport needs, and the rest one by one", async (app) => {
  // Sizes that are known: nothing but the offset asks for rows.
  let probe = await mountList(app, { items: () => numbers(COUNT), size: () => 40, itemSize: 40 })
  let { list, scroll } = probe
  scroll.scrollTo({ y: 40_000, behavior: "instant" })
  await app.settle()
  expect(list.mounted()).toEqual({ start: 993, end: 1017 })
  let ends: number[] = []
  for (let i = 0; i < 4; i++) {
    scroll.scrollBy({ y: 80, behavior: "instant" })
    await steps(app, probe, 1)
    ends.push(list.mounted().end)
  }
  // Two rows a frame: one comes in until half of the overscan is left.
  expect(ends).toEqual([1018, 1019, 1020, 1022])
  // The others when the list has come to rest.
  await app.advance(400)
  expect(list.mounted()).toEqual({ start: 1001, end: 1025 })
})

test("a list that comes to rest asks for the rest of its rows itself, when no frame follows", async (app) => {
  let probe = await mountList(app, { items: () => numbers(COUNT), size: () => 40, itemSize: 40 })
  let { list, scroll } = probe
  scroll.scrollTo({ y: 40_000, behavior: "instant" })
  await app.settle()
  let timers: (() => void)[] = []
  let set = globalThis.setTimeout
  globalThis.setTimeout = ((fn: () => void) => timers.push(fn)) as never
  try {
    for (let i = 0; i < 4; i++) {
      scroll.scrollBy({ y: 80, behavior: "instant" })
      await steps(app, probe, 1)
    }
    expect(list.mounted().end).toBe(1022)
    // It was set as the list moved: it looks again.
    for (let fn of timers.splice(0)) fn()
    for (let fn of timers.splice(0)) fn()
  } finally {
    globalThis.setTimeout = set
  }
  expect(list.mounted()).toEqual({ start: 1001, end: 1025 })
})

test("the estimate stands while the list moves, and follows the rows when it is at rest", async (app) => {
  // The first rows are short, the ones that follow are not.
  let probe = await mountList(app, {
    items: () => numbers(COUNT),
    size: (item) => (item < 40 ? 20 : 100),
  })
  let { list } = probe
  let far = () => list.rowBox(COUNT - 1).size
  expect(far()).toBe(20)
  let move = await drag(app, 390)
  for (let i = 0; i < 60; i++) {
    await move(i % 2 ? 0 : -6)
    probe.scroll.scrollBy({ y: 40, behavior: "instant" })
  }
  await steps(app, probe, 1)
  expect(far()).toBe(20)
  let first = list.visible().start
  let at = placeOf(probe, first)
  await app.advance(500)
  expect(far() > 40).toBe(true)
  // The far rows moved, and nothing in view did.
  expect(list.visible().start).toBe(first)
  expect(Math.abs(placeOf(probe, first) - at) < ROUNDING).toBe(true)
})

test("the estimate follows rows that change size at rest, and not for a small difference", async (app) => {
  let [more, setMore] = createSignal(0)
  let { list } = await mountList(app, { items: () => numbers(COUNT), size: () => 50 + more() })
  let far = () => list.rowBox(COUNT - 1).size
  expect(far()).toBe(50)
  setMore(2)
  await app.advance(500)
  expect(list.rowBox(0).size).toBe(52)
  expect(far()).toBe(50)
  setMore(50)
  await app.advance(500)
  expect(far()).toBe(100)
})

test("a scroll to a far row lands there although the estimate stands", async (app) => {
  let probe = await mountList(app, {
    items: () => numbers(COUNT),
    size: (item) => (item < 40 ? 20 : 100 + (item % 13)),
  })
  for (let behavior of ["instant", "smooth"] as const) {
    probe.list.scrollToIndex(5000, { align: "start", behavior })
    await app.settle()
    expect(Math.abs(placeOf(probe, 5000)) < ROUNDING).toBe(true)
    probe.list.scrollToIndex(0, { behavior: "instant" })
    await app.settle()
  }
})

for (let [tall, short] of [
  [600, 12],
  [300, 30],
] as const) {
  for (let estimate of [undefined, tall]) {
    test(`rows of ${short} px ahead of rows of ${tall} px, estimate ${estimate}: no frame shows a hole`, async (app) => {
      let size = (item: number) => (item < 2000 ? short : tall)
      let probe = await mountList(app, {
        items: () => numbers(4000),
        size,
        estimatedItemSize: estimate,
      })
      let { list, scroll } = probe
      for (let back of [250, 400, 650, 1000, 3000]) {
        for (let behavior of ["instant", "auto"] as const) {
          list.scrollToIndex(2003, { align: "start", behavior: "instant" })
          await app.settle()
          scroll.scrollBy({ y: -3 * tall - back, behavior })
          await steps(app, probe, behavior === "instant" ? 3 : 40)
          // And on, among the short rows.
          scroll.scrollBy({ y: -back, behavior })
          await steps(app, probe, behavior === "instant" ? 3 : 40)
        }
      }
    })
  }
}

test("small rows where big ones were guessed: no frame of a glide back shows a hole", async (app) => {
  let sizes = [57, 16, 106, 11, 650, 33, 17, 25, 180, 20, 400, 12]
  let probe = await mountList(app, {
    items: () => numbers(4000),
    size: (item) => sizes[(item * 7) % sizes.length]!,
    estimatedItemSize: 500,
  })
  for (let [k, distance] of [1500, 2500, 4000, 700].entries()) {
    probe.list.scrollToIndex(900 * (k + 1), { align: "start", behavior: "instant" })
    await app.settle()
    for (let pass = 0; pass < 3; pass++) {
      probe.scroll.scrollBy({ y: -distance })
      await steps(app, probe, 45)
    }
  }
})

for (let tall of [600, 900]) {
  for (let overscan of [undefined, 1000]) {
    test(`a glide from rows of ${tall} px far into rows of 12 px, overscan ${overscan}: no frame shows a hole`, async (app) => {
      let probe = await mountList(app, {
        items: () => numbers(4000),
        size: (item) => (Math.floor(item / 1000) % 2 ? tall : 12),
        overscan,
      })
      let { list } = probe
      for (let [from, to] of [
        [1005, 900],
        [1990, 2300],
        [3005, 2100],
      ] as const) {
        // Among the tall rows for long enough that the estimate is theirs.
        list.scrollToIndex(from, { align: "start", behavior: "instant" })
        await app.advance(500)
        list.scrollToIndex(to, { align: "start", behavior: "smooth" })
        await steps(app, probe, 60)
      }
    })
  }
}

test("the last round of a frame mounts no row ahead of those in view", async (app) => {
  // Lists that are still short of rows in it: what it mounts is painted ahead
  // of being measured.
  for (let [seed, from] of [[1180, 600]] as const) {
    let r = random(seed)
    let sizes = numbers(1000).map(() => {
      let kind = r()
      if (kind < 0.1) return 0
      if (kind < 0.5) return Math.round(4 + 35 * r())
      return Math.round(kind < 0.8 ? 40 + 160 * r() : 300 + 600 * r())
    })
    let probe = await mountList(app, {
      items: () => numbers(1000),
      size: (item) => sizes[item]!,
      estimatedItemSize: 500,
      overscan: 20,
    })
    probe.list.scrollToIndex(from, { align: "start", behavior: "instant" })
    await app.settle()
    probe.scroll.scrollBy({ y: -3000 })
    let stopped = 0
    for (let f = 0; f < 10; f++) {
      await app.frame()
      let frame = frameOf(app, probe)
      stopped += frame.stopped
      expect({ f, hole: blank(frame) > VIEW / 10 }).toEqual({ f, hole: false })
    }
    expect(stopped > 0).toBe(true)
  }
})

// Lists that take a third batch of rows in a frame, or far more rows in one
// than the mean of the last batch says.
for (let seed of [2, 10, 24, 30, 60]) {
  test(`glides over rows of any size, list ${seed}: no frame shows a hole`, async (app) => {
    let r = random(seed)
    let sizes = numbers(1000).map(() => {
      let kind = r()
      return Math.round(kind < 0.5 ? 5 + 35 * r() : kind < 0.8 ? 40 + 160 * r() : 300 + 600 * r())
    })
    let probe = await mountList(app, {
      items: () => numbers(1000),
      size: (item) => sizes[item]!,
      estimatedItemSize: 500,
    })
    probe.list.scrollToIndex(600, { align: "start", behavior: "instant" })
    await app.settle()
    for (let to of [450, 700, 100]) {
      probe.list.scrollToIndex(to, { align: "start", behavior: "smooth" })
      for (let f = 0; f < 60; f++) {
        await app.frame()
        let hole = blank(frameOf(app, probe)) > GAP
        expect({ to, f, hole }).toEqual({ to, f, hole: false })
      }
    }
  })
}

for (let overscan of [0, 250]) {
  test(`scrollToIndex over rows that were guessed far too big, overscan ${overscan}: the row is there`, async (app) => {
    let size = (item: number) => [400, 150, 40, 12, 4][Math.floor((item % 30) / 6)]!
    let probe = await mountList(app, {
      items: () => numbers(3000),
      size,
      estimatedItemSize: 2000,
      overscan,
    })
    for (let row = 200; row < 3000; row += 97) {
      probe.list.scrollToIndex(row, { align: "end", behavior: "instant" })
      await app.settle()
      let end = getBoundingBox(probe.nodes.get(row) ?? { id: -1 })
      expect({ row, end: Math.round((end?.y ?? NaN) + size(row)) }).toEqual({ row, end: VIEW })
    }
  })
}

test("without an overscan, the rows of a glide back move together whatever they measure", async (app) => {
  // What this list measures in the last round of a frame, 600 px back.
  let r = random(6)
  let sizes = numbers(6000).map(() => {
    let kind = r()
    if (kind < 0.1) return 0
    if (kind < 0.5) return 10 + Math.floor(r() * 30)
    if (kind < 0.8) return 40 + Math.floor(r() * 160)
    if (kind < 0.9) return 300 + Math.floor(r() * 600)
    return 20 + Math.floor(r() * 140)
  })
  let known = { offset: 0, sizes: new Map(sizes.entries()) }
  let list = { items: () => numbers(6000), size: (item: number) => sizes[item]!, overscan: 0 }
  let probes = await mountLists(app, [{ ...list, initialState: known }, list])
  for (let { list } of probes) list.scrollToIndex(5900, { align: "start", behavior: "instant" })
  await app.settle()
  for (let { scroll } of probes) scroll.scrollBy({ y: -600 })
  for (let f = 0; f < 40; f++) {
    await app.frame()
    let [there, here] = probes.map((probe) => frameOf(app, probe).rows)
    for (let [item, { at, size }] of here!) {
      if (at + size <= 0 || at >= VIEW || !there!.has(item)) continue
      let off = Math.abs(at - there!.get(item)!.at)
      if (off > GAP) expect({ f, item, off }).toBe("in place")
    }
  }
})

test("rows as wide as nobody guessed: a horizontal jump back shows no hole", async (app) => {
  let wide = (i: number) => (scattered(i) < 0.8 ? 10 + 90 * scattered(i + 7) : 700)
  let probe = await mountList(app, {
    items: () => numbers(4000),
    size: wide,
    horizontal: true,
    estimatedItemSize: 500,
    layout: { width: VIEW, height: WIDTH },
  })
  let cover = () => {
    let covered = 0
    for (let node of probe.nodes.values()) {
      let box = getBoundingBox(node)
      if (box) covered += Math.max(0, Math.min(VIEW, box.x + box.width) - Math.max(0, box.x))
    }
    return covered
  }
  for (let i = 0; i < 60; i++) {
    if (i % 10 === 0) {
      probe.list.scrollToIndex(3900 - i * 40, { align: "start", behavior: "instant" })
      await app.settle()
    }
    probe.scroll.scrollBy({ x: -100 - 900 * scattered(i), behavior: "instant" })
    await app.frame()
    expect({ i, hole: VIEW - cover() > GAP }).toEqual({ i, hole: false })
  }
})

// ---- The end of the list, the edges of a scroll ----

for (let estimate of [20, 40, 90]) {
  test(`the end is the last row, also where the estimate is ${estimate} px`, async (app) => {
    let [items, setItems] = createSignal(numbers(1000))
    let probe = await mountList(app, { items, estimatedItemSize: estimate })
    let atEnd = (item: number) =>
      expect(Math.abs(placeOf(probe, item) - (VIEW - actual(item))) < 0.5).toBe(true)
    probe.scroll.scrollTo({ y: Infinity, behavior: "instant" })
    await steps(app, probe, 3)
    atEnd(999)
    // The rows in view go, and the list ends ahead of where they were.
    setItems(numbers(900))
    await steps(app, probe, 3)
    atEnd(899)
  })
}

test("nearest, for a row taller than the view: the edge that comes in first", async (app) => {
  let probe = await mountList(app, { items: () => numbers(100), size: () => 600 })
  let { list } = probe
  list.scrollToIndex(50, { behavior: "instant" })
  await app.settle()
  expect(Math.abs(placeOf(probe, 50)) < ROUNDING).toBe(true)
  list.scrollToIndex(40, { behavior: "instant" })
  await app.settle()
  expect(Math.abs(placeOf(probe, 40) - (VIEW - 600)) < ROUNDING).toBe(true)
  // It fills the view: there is nothing to scroll for.
  probe.scroll.scrollBy({ y: 50, behavior: "instant" })
  await app.settle()
  let at = placeOf(probe, 40)
  probe.scroll.scrollBy({ y: -100, behavior: "instant" })
  await app.settle()
  list.scrollToIndex(40, { behavior: "instant" })
  await app.settle()
  expect(Math.abs(placeOf(probe, 40) - at - 100) < ROUNDING).toBe(true)
})

test("nearest, in the step that changes the data: the edge is the one of the new data", async (app) => {
  let [items, setItems] = createSignal(numbers(1000))
  let probe = await mountList(app, { items })
  probe.list.scrollToIndex(500, { align: "start", behavior: "instant" })
  await app.settle()
  // Index 300 is above the view now, and below it without the first 400 rows.
  setItems(numbers(600, 400))
  probe.list.scrollToIndex(300, { behavior: "instant" })
  await app.settle()
  expect(Math.abs(placeOf(probe, 700) - (VIEW - actual(700))) < 0.5).toBe(true)
})

// ---- The sizes ----

test("itemSize taken away: the rows keep the sizes they have, and the first one its place", async (app) => {
  let [known, setKnown] = createSignal(true)
  let probe = await mountList(app, {
    items: () => numbers(3000),
    get itemSize() {
      return known() ? actual : undefined
    },
  })
  probe.list.scrollToIndex(1000, { align: "start", behavior: "instant" })
  await app.settle()
  probe.scroll.scrollBy({ y: 11, behavior: "instant" })
  await app.settle()
  let told = 0
  let watched = createRoot((dispose) => {
    createEffect(
      () => probe.list.size(),
      (size) => void (told = size),
    )
    return dispose
  })
  let at = placeOf(probe, 1000)
  setKnown(false)
  await steps(app, probe, 3)
  expect(Math.abs(placeOf(probe, 1000) - at) < ROUNDING).toBe(true)
  // The rows that are there are the ones to guess the others by.
  let { start, end } = probe.list.mounted()
  let sum = 0
  for (let row = start; row < end; row++) sum += actual(row)
  expect(Math.abs(probe.list.rowBox(2500).size - sum / (end - start)) < 1).toBe(true)
  expect(told).toBe(probe.list.size())
  watched()
  expect(probe.list.rowBox(1003).measured).toBe(true)
  expect(probe.list.rowBox(2500).measured).toBe(false)
  setKnown(true)
  await steps(app, probe, 3)
  expect(Math.abs(placeOf(probe, 1000) - at) < ROUNDING).toBe(true)
})

test("text that wraps at another width: the rows are measured again, and no frame shows a hole", async (app) => {
  let [width, setWidth] = createSignal(300)
  let probe = { nodes: new Map() } as Probe
  await app.mount(() => (
    <VirtualList
      each={numbers(2000)}
      scrollRef={(s) => (probe.scroll = s)}
      virtualizerRef={(v) => (probe.list = v)}
      layout={{ width: width(), height: VIEW }}
    >
      {(item: number) => (
        <view ref={(n: { id: number }) => void probe.nodes.set(item, n)}>
          <text>{"some words that wrap ".repeat(1 + (item % 7))}</text>
        </view>
      )}
    </VirtualList>
  ))
  await app.settle()
  probe.list.scrollToIndex(1000, { align: "start", behavior: "instant" })
  await app.settle()
  let tall = probe.list.rowBox(1000 + 6).size
  let move = await drag(app, 380)
  for (let i = 0; i < 5; i++) await move(-5)
  for (let i = 0; i < 40; i++) {
    // The window is resized under the finger.
    setWidth(300 - 4 * i)
    let first = probe.list.visible().start
    let at = placeOf(probe, first)
    await move(-3)
    let frame = frameOf(app, probe)
    expect({ i, hole: blank(frame) > GAP, stopped: frame.stopped }).toEqual({
      i,
      hole: false,
      stopped: 0,
    })
    expect(Math.abs(frame.rows.get(first)!.at - (at - 3)) < 0.5).toBe(true)
  }
  expect(probe.list.rowBox(1000 + 6).size > tall).toBe(true)
})

// ---- Rows that wait ----

/** A promise and what settles it. */
function gate() {
  let open!: () => void
  let fail!: (error: Error) => void
  let opened = new Promise<void>((resolve, reject) => {
    open = resolve
    fail = reject
  })
  return { opened, open, fail }
}

test("rows that wait for data: their fallbacks are measured, then their content", async (app) => {
  let data = gate()
  let probe = { nodes: new Map() } as Probe
  function Late(props: { item: number }) {
    let text = createMemo(async () => {
      await data.opened
      if (props.item === 503) throw new Error("no row 503")
      return `row ${props.item}`
    })
    return <view height={actual(props.item)} label={text()} />
  }
  await app.mount(() => (
    <VirtualList
      each={numbers(1000)}
      scrollRef={(s) => (probe.scroll = s)}
      virtualizerRef={(v) => (probe.list = v)}
      layout={{ width: WIDTH, height: VIEW }}
    >
      {(item: number) => (
        <view ref={(n: { id: number }) => void probe.nodes.set(item, n)} flexShrink={0}>
          <Errored fallback={<view height={15} label="failed" />}>
            <Loading fallback={<view height={20} label="waits" />}>
              <Late item={item} />
            </Loading>
          </Errored>
        </view>
      )}
    </VirtualList>
  ))
  await app.settle()
  probe.list.scrollToIndex(500, { align: "start", behavior: "instant" })
  await steps(app, probe, 3)
  expect(probe.list.rowBox(500).size).toBe(20)
  data.open()
  await app.settle()
  await steps(app, probe, 2)
  expect(Math.abs(placeOf(probe, 500)) < 0.5).toBe(true)
  expect(probe.list.rowBox(501)).toMatchObject({ size: actual(501), measured: true })
  expect(probe.list.rowBox(503)).toMatchObject({ size: 15, measured: true })
  expect(app.find({ label: "failed" }).exists).toBe(true)
  probe.scroll.scrollBy({ y: 2000 })
  await steps(app, probe, 60)
})

test("changes of the data that wait for a row: what is measured and scrolled meanwhile counts", async (app) => {
  let data = gate()
  let [items, setItems] = createSignal(numbers(1000))
  let [extra, setExtra] = createSignal(0)
  let probe = { nodes: new Map() } as Probe
  function Late() {
    let text = createMemo(async () => {
      await data.opened
      return "late"
    })
    return <view height={50} label={text()} />
  }
  await app.mount(() => (
    <VirtualList
      each={items()}
      scrollRef={(s) => (probe.scroll = s)}
      virtualizerRef={(v) => (probe.list = v)}
      layout={{ width: WIDTH, height: VIEW }}
    >
      {(item: number) => (
        <view ref={(n: { id: number }) => void probe.nodes.set(item, n)} flexShrink={0}>
          <Show
            when={item < 0}
            fallback={<view height={actual(item) + (item === 498 ? extra() : 0)} />}
          >
            <Late />
          </Show>
        </view>
      )}
    </VirtualList>
  ))
  await app.settle()
  probe.list.scrollToIndex(500, { align: "start", behavior: "instant" })
  await app.settle()
  // The new row waits, and with it the change of the data that brings it.
  let at = items().indexOf(500)
  setItems([...items().slice(0, at), -1, ...items().slice(at)])
  await app.settle()
  expect(app.find({ label: "late" }).exists).toBe(false)
  // A second change on top of it.
  setItems((now) => now.filter((item) => item < 0 || item >= 10))
  await app.settle()
  setExtra(40)
  await app.settle()
  expect(Math.abs(placeOf(probe, 500)) < ROUNDING).toBe(true)
  probe.scroll.scrollBy({ y: 20, behavior: "instant" })
  await app.settle()
  expect(Math.abs(placeOf(probe, 500) + 20) < ROUNDING).toBe(true)
  // What an app reads meanwhile is of the rows on the screen.
  let { start, end } = probe.list.mounted()
  expect(start < 500 && start > 480 && end > 500).toBe(true)
  expect(probe.list.rowBox(498).size).toBe(actual(498) + 40)

  data.open()
  await app.settle()
  await steps(app, probe, 2)
  expect(app.find({ label: "late" }).exists).toBe(true)
  expect(probe.list.size() > 0 && items().indexOf(500)).toBe(491)
  expect(Math.abs(placeOf(probe, 500) + 20) < ROUNDING).toBe(true)
  expect(probe.list.rowBox(items().indexOf(498))).toMatchObject({
    size: actual(498) + 40,
    measured: true,
  })
})

for (let boundary of [true, false]) {
  for (let keyed of [undefined, false, (item: number) => `row ${item}`] as const) {
    let how = `${boundary ? "in" : "without"} a <Loading>, keyed ${typeof keyed}`
    test(`data that loads more, ${how}: the list scrolls on meanwhile`, async (app) => {
      let gates = [gate(), gate()]
      let [page, setPage] = createSignal(0)
      let items = createMemo(async () => {
        let at = page()
        await gates[at]!.opened
        return numbers(1000 * (at + 1))
      })
      let probe = { nodes: new Map(), mounted: [], gone: [] } as unknown as ListProbe
      let list = () => NumberList({ items: () => items(), keyed, probe } as never)
      await app.mount(() =>
        boundary ? <Loading fallback={<view label="loading" />}>{list()}</Loading> : list(),
      )
      await app.settle()
      expect(app.find({ label: "loading" }).exists).toBe(boundary)
      gates[0]!.open()
      await app.settle()
      probe.list.scrollToIndex(500, { align: "start", behavior: "instant" })
      await app.settle()
      setPage(1)
      await app.frame()
      // Far past the rows that were there when the load began.
      for (let i = 0; i < 40; i++) {
        let { start } = probe.list.visible()
        let at = placeOf(probe, start + 1)
        probe.scroll.scrollBy({ y: 40, behavior: "instant" })
        await steps(app, probe, 1)
        expect({ i, by: Math.round(placeOf(probe, start + 1) - at) }).toEqual({ i, by: -40 })
      }
      expect(probe.list.visible().start > 520).toBe(true)
      let { start } = probe.list.visible()
      let at = placeOf(probe, start)
      gates[1]!.open()
      await app.settle()
      await steps(app, probe, 2)
      expect(Math.abs(placeOf(probe, start) - at) < ROUNDING).toBe(true)
      probe.list.scrollToIndex(1500, { align: "start", behavior: "instant" })
      await steps(app, probe, 2)
      expect(Math.abs(placeOf(probe, 1500)) < ROUNDING).toBe(true)
    })
  }
}

/** A list whose data changed, with a new row that waits: what it shows is from
 * before the change until `open()`. */
async function waitingList(app: TestApp, more = 0) {
  let data = gate()
  let [items, setItems] = createSignal(numbers(1000))
  let [extra, setExtra] = createSignal(more)
  let [behind, setBehind] = createSignal(0)
  let sizeOf = (item: number) =>
    actual(item) + (item === 498 ? extra() : item === 502 ? behind() : 0)
  let probe = { nodes: new Map(), mounted: [], gone: [] } as unknown as ListProbe
  function Late() {
    let text = createMemo(async () => {
      await data.opened
      return "late"
    })
    return <view height={50} label={text()} />
  }
  await app.mount(() => (
    <VirtualList
      each={items()}
      scrollRef={(s) => (probe.scroll = s)}
      virtualizerRef={(v) => (probe.list = v)}
      layout={{ width: WIDTH, height: VIEW }}
    >
      {(item: number) => {
        probe.mounted.push(item)
        onCleanup(() => void probe.gone.push(item))
        return (
          <view ref={(n: { id: number }) => void probe.nodes.set(item, n)} flexShrink={0}>
            <Show when={item < 0} fallback={<view height={sizeOf(item)} />}>
              <Late />
            </Show>
          </view>
        )
      }}
    </VirtualList>
  ))
  await app.settle()
  probe.list.scrollToIndex(500, { align: "start", behavior: "instant" })
  await app.settle()
  setItems([...numbers(500), -1, ...numbers(500, 500)])
  await app.settle()
  expect(app.find({ label: "late" }).exists).toBe(false)
  return { probe, setItems, setExtra, setBehind, open: data.open }
}

test("a change that waits: rows measured and let go meanwhile move nothing when it comes", async (app) => {
  let { probe, setItems, setExtra, open } = await waitingList(app)
  setExtra(40)
  await app.settle()
  probe.scroll.scrollBy({ y: 3000, behavior: "instant" })
  await app.settle()
  let { start } = probe.list.visible()
  let at = placeOf(probe, start)
  // With another change in the step that ends the wait.
  setItems((now) => now.filter((item) => item !== 3))
  open()
  await steps(app, probe, 3)
  expect(Math.abs(placeOf(probe, start) - at) < ROUNDING).toBe(true)
})

test("a change that waits: a row that shrinks in a glide leaves the rows in view, also when it comes", async (app) => {
  let { probe, setExtra, open } = await waitingList(app, 700)
  probe.scroll.scrollBy({ y: 100 })
  await app.frame(3)
  setExtra(0)
  await app.settle()
  expect(Math.abs(placeOf(probe, 500) + 100) < ROUNDING).toBe(true)
  let count = probe.gone.length
  open()
  await steps(app, probe, 2)
  expect(app.find({ label: "late" }).exists).toBe(true)
  expect(probe.gone.slice(count).filter((item) => item >= 500 && item < 505)).toEqual([])
  expect(Math.abs(placeOf(probe, 501) - (placeOf(probe, 500) + actual(500))) < ROUNDING).toBe(true)
})

for (let more of [false, true]) {
  test(`a change that waits${more ? ", and one more with it" : ""}: scrolled past where it is, it moves nothing in view`, async (app) => {
    let { probe, setItems, open } = await waitingList(app)
    // The new row is behind the first one in view then.
    probe.scroll.scrollBy({ y: -200, behavior: "instant" })
    await app.settle()
    let { start } = probe.list.visible()
    expect(start < 499).toBe(true)
    let at = placeOf(probe, start)
    if (more) setItems((now) => now.filter((item) => item !== 600))
    open()
    await steps(app, probe, 3)
    expect(app.find({ label: "late" }).exists).toBe(true)
    expect(Math.abs(placeOf(probe, start) - at) < ROUNDING).toBe(true)
  })
}

test("a change that waits: scrollToIndex lands on the row, whatever changes size on the way", async (app) => {
  let { probe, setExtra, setBehind } = await waitingList(app)
  probe.list.scrollToIndex(504, { align: "start" })
  await app.frame(3)
  setExtra(40)
  setBehind(40)
  await app.settle()
  expect(probe.list.rowBox(498).size).toBe(actual(498) + 40)
  expect(Math.abs(placeOf(probe, 504)) < 0.5).toBe(true)
})

/** A list at row 500 where row LATE waits, and all of it for `open()`: the row
 * has no <Loading>. */
const LATE = 520
async function lateRow(app: TestApp) {
  let data = gate()
  let [grown, setGrown] = createSignal(-1)
  let sizeOf = (item: number) => actual(item) + (item === grown() ? 30 : 0)
  let probe = { nodes: new Map(), mounted: [], gone: [] } as unknown as ListProbe
  function Late() {
    let text = createMemo(async () => {
      await data.opened
      return "late"
    })
    return <view height={50} label={text()} />
  }
  await app.mount(() => (
    <VirtualList
      each={numbers(1000)}
      scrollRef={(s) => (probe.scroll = s)}
      virtualizerRef={(v) => (probe.list = v)}
      layout={{ width: WIDTH, height: VIEW }}
    >
      {(item: number) => {
        probe.mounted.push(item)
        return (
          <view ref={(n: { id: number }) => void probe.nodes.set(item, n)} flexShrink={0}>
            <Show when={item === LATE} fallback={<view height={sizeOf(item)} />}>
              <Late />
            </Show>
          </view>
        )
      }}
    </VirtualList>
  ))
  await app.settle()
  probe.list.scrollToIndex(500, { align: "start", behavior: "instant" })
  await app.settle()
  return { probe, setGrown, open: data.open }
}

/** Collects the warnings of the console while `body` runs. */
async function warningsOf(body: (warnings: string[]) => Promise<void>) {
  let warnings: string[] = []
  let warn = console.warn
  console.warn = (...args: unknown[]) => void warnings.push(args.join(" "))
  try {
    await body(warnings)
  } finally {
    console.warn = warn
  }
}

test("a row that waits without a <Loading>: made once while it is in reach, and one warning when the view runs out of rows", async (app) => {
  let { probe, open } = await lateRow(app)
  let { scroll, list, mounted } = probe
  await warningsOf(async (warnings) => {
    let times = () => mounted.filter((item) => item === LATE).length
    let holes = 0
    /** Scrolls past the row. */
    let pass = async (by: number) => {
      for (let i = 0; i < 60; i++) {
        scroll.scrollBy({ y: by, behavior: "instant" })
        await app.frame()
        if (blank(frameOf(app, probe)) > GAP) holes++
        expect({ i, warned: warnings.length > 0 }).toEqual({ i, warned: holes > 0 })
      }
    }
    await pass(40)
    expect(holes > 0).toBe(true)
    expect(times()).toBe(1)
    // It is out of reach, and the list has gone on without it.
    expect(list.visible().start > LATE).toBe(true)
    expect(blank(frameOf(app, probe)) < GAP).toBe(true)
    await pass(-40)
    expect(times()).toBe(2)
    expect(warnings.length).toBe(1)
    expect(warnings[0]!).toContain("Put a <Loading> in the row")
  })
  open()
  await app.settle()
})

for (let far of [false, true]) {
  test(`a row that waits in the step of a scroll, ${far ? "with all the others" : "at the end"}: what is measured meanwhile counts when it comes`, async (app) => {
    let { probe, setGrown, open } = await lateRow(app)
    let { scroll, list, mounted, nodes } = probe
    let top = list.mounted().start
    while (!mounted.includes(LATE)) {
      top = list.mounted().start
      scroll.scrollBy({ y: far ? 1000 : 150, behavior: "instant" })
      await app.frame()
    }
    // The first row is on the screen, and not among the rows that wait.
    expect(list.mounted().start).toBe(top)
    setGrown(top)
    await app.settle()
    expect(list.rowBox(top).size).toBe(actual(top) + 30)
    expect(mounted.filter((item) => item === LATE).length).toBe(1)
    let { start } = list.visible()
    let at = far ? undefined : placeOf(probe, start)
    open()
    for (let f = 0; f < 4; f++) {
      await app.frame()
      let there = getBoundingBox(nodes.get(LATE)!)
      if (!there) continue
      // Where the layout has the row is where the sizes say.
      let box = list.rowBox(LATE).start - scroll.position().y
      expect({ f, off: Math.round(there.y - box) }).toEqual({ f, off: 0 })
    }
    expect(getBoundingBox(nodes.get(LATE)!)).not.toBe(null)
    expect(list.mounted().start > top).toBe(true)
    if (at !== undefined) expect(Math.abs(placeOf(probe, start) - at) < ROUNDING).toBe(true)
  })
}

test("a row that waits and goes out of reach again: the rows on the screen stay in place", async (app) => {
  let { probe } = await lateRow(app)
  let { scroll, mounted } = probe
  while (!mounted.includes(LATE)) {
    scroll.scrollBy({ y: 150, behavior: "instant" })
    await app.frame()
  }
  for (let by of [-200, -50, 0]) {
    let { start } = probe.list.visible()
    let at = placeOf(probe, start)
    scroll.scrollBy({ y: by, behavior: "instant" })
    await steps(app, probe, 1)
    expect(Math.abs(placeOf(probe, start) - (at - by)) < ROUNDING).toBe(true)
  }
})

test("first rows that wait: the fallback stands until they are there", async (app) => {
  let data = gate()
  let [items, setItems] = createSignal<number[]>([])
  function Late(props: { item: number }) {
    let text = createMemo(async () => {
      await data.opened
      return `row ${props.item}`
    })
    return <view height={50} label={text()} />
  }
  await app.mount(() => (
    <VirtualList
      each={items()}
      fallback={<view label="nothing" height={20} />}
      layout={{ width: WIDTH, height: VIEW }}
    >
      {(item: number) => <Late item={item} />}
    </VirtualList>
  ))
  await app.settle()
  setItems([1, 2])
  await app.settle()
  expect(app.find({ label: "nothing" }).exists).toBe(true)
  data.open()
  await app.settle()
  expect(app.find({ label: "nothing" }).exists).toBe(false)
  expect(app.find({ label: "row 2" }).exists).toBe(true)
})

// ---- Types ----

/** An app's own list: it takes every form of `keyed`, and hands it on. */
function Boxed<T>(props: VirtualListProps<T>) {
  return <VirtualList {...props} layout={{ width: WIDTH, height: VIEW }} />
}

test("a component of an app takes VirtualListProps and hands them on", async (app) => {
  await app.mount(() => (
    <view>
      <Boxed each={["a", "b"]}>
        {(item: string, index: Accessor<number>) => <text>{`item ${item} ${index()}`}</text>}
      </Boxed>
      <Boxed each={["a", "b"]} keyed={false}>
        {(item: Accessor<string>, index: number) => <text>{`index ${item()} ${index}`}</text>}
      </Boxed>
      <Boxed each={["a", "b"]} keyed={(item: string) => item}>
        {(item: Accessor<string>, index: Accessor<number>) => (
          <text>{`key ${item()} ${index()}`}</text>
        )}
      </Boxed>
    </view>
  ))
  await app.settle()
  for (let form of ["item", "index", "key"]) {
    expect(app.find({ text: `${form} b 1` }).exists).toBe(true)
  }
})

test("a header that grows pushes the rows only while it is in view", async (app) => {
  let [height, setHeight] = createSignal(100)
  let probe!: Probe
  let mounts = 0
  let props = { nodes: new Map() } as Probe
  await app.mount(() => (
    <VirtualList
      each={numbers(1000)}
      header={<view label="header" height={height()} />}
      footer={<view label="footer" height={70} />}
      scrollRef={(s) => (props.scroll = s)}
      virtualizerRef={(v) => (props.list = v)}
      layout={{ width: WIDTH, height: VIEW }}
    >
      {(item: number) => (
        mounts++,
        (<view ref={(n: { id: number }) => void props.nodes.set(item, n)} height={actual(item)} />)
      )}
    </VirtualList>
  ))
  probe = props
  await app.settle()
  expect(probe.list.rowBox(0).start).toBe(100)
  setHeight(150)
  await app.frame()
  expect(placeOf(probe, 0)).toBe(150)
  expect(probe.scroll.offset().y).toBe(0)

  probe.scroll.scrollTo({ y: 60, behavior: "instant" })
  await app.settle()
  setHeight(180)
  await app.frame()
  expect(placeOf(probe, 0)).toBe(120)

  probe.list.scrollToIndex(20, { align: "start", behavior: "instant" })
  await app.settle()
  let before = mounts
  for (let size of [400, 30, 0, 250]) {
    setHeight(size)
    await app.frame()
    expect({ size, at: Math.round(placeOf(probe, 20)) }).toEqual({ size, at: 0 })
  }
  expect(mounts).toBe(before)
  // The footer is in the range: the last row stops ahead of it.
  probe.list.scrollToIndex(999, { align: "end", behavior: "instant" })
  await app.settle()
  expect(Math.abs(placeOf(probe, 999) - (VIEW - actual(999))) < 0.5).toBe(true)
  probe.scroll.scrollTo({ y: Infinity, behavior: "instant" })
  await app.settle()
  expect(Math.abs(app.find({ label: "footer" }).box.y - (VIEW - 70)) < 0.5).toBe(true)
})

test("a mounted row out of view that changes size moves nothing in view", async (app) => {
  let [extra, setExtra] = createSignal(0)
  let probe = await mountList(app, {
    items: () => numbers(1000),
    size: (item) => actual(item) + (item === 498 || item === 510 ? extra() : 0),
  })
  probe.list.scrollToIndex(500, { align: "start", behavior: "instant" })
  await app.settle()
  let gone = probe.gone.length
  for (let size of [35, 0, 120]) {
    setExtra(size)
    await steps(app, probe, 1)
    expect(Math.abs(placeOf(probe, 500)) < ROUNDING).toBe(true)
  }
  expect(probe.gone.slice(gone).every((item) => Math.abs(item - 500) > 1)).toBe(true)
})

test("a row that changes size in the frame that scrolls it in moves nothing that was in view", async (app) => {
  let [extra, setExtra] = createSignal(0)
  let probe = await mountList(app, {
    items: () => numbers(1000),
    size: (item) => actual(item) + (item === 499 ? extra() : 0),
  })
  probe.list.scrollToIndex(500, { align: "start", behavior: "instant" })
  await app.settle()
  setExtra(40)
  probe.scroll.scrollBy({ y: -20, behavior: "instant" })
  await steps(app, probe, 1)
  expect(Math.abs(placeOf(probe, 500) - 20) < ROUNDING).toBe(true)
})

test("another width: every row has another height, and the first one stays", async (app) => {
  let [width, setWidth] = createSignal(300)
  let probe = { nodes: new Map() } as Probe
  await app.mount(() => (
    <VirtualList
      each={numbers(1000)}
      scrollRef={(s) => (probe.scroll = s)}
      virtualizerRef={(v) => (probe.list = v)}
      layout={{ width: width(), height: VIEW }}
    >
      {(item: number) => (
        <view ref={(n: { id: number }) => void probe.nodes.set(item, n)}>
          <text>{"some words that wrap ".repeat(1 + (item % 7))}</text>
        </view>
      )}
    </VirtualList>
  ))
  await app.settle()
  probe.list.scrollToIndex(500, { align: "start", behavior: "instant" })
  await app.settle()
  for (let next of [180, 420, 240]) {
    setWidth(next)
    let [frame] = await steps(app, probe, 2)
    expect(Math.abs(frame!.rows.get(500)!.at) < 0.5).toBe(true)
  }
})

test("another height of the view is filled in its frame", async (app) => {
  let [height, setHeight] = createSignal(200)
  let probe = await mountList(app, {
    items: () => numbers(1000),
    get layout() {
      return { width: WIDTH, height: height() }
    },
  })
  for (let next of [700, 120, 500]) {
    setHeight(next)
    await steps(app, probe, 2, next)
  }
})

test("another estimate, overscan or view size mounts no row again", async (app) => {
  let [overscan, setOverscan] = createSignal(250)
  let [estimate, setEstimate] = createSignal<number | undefined>(undefined)
  let probe = await mountList(app, {
    items: () => numbers(1000),
    get overscan() {
      return overscan()
    },
    get estimatedItemSize() {
      return estimate()
    },
  })
  probe.list.scrollToIndex(500, { align: "start", behavior: "instant" })
  await app.settle()
  let count = probe.mounted.length
  setEstimate(70)
  await app.settle()
  expect(Math.abs(placeOf(probe, 500)) < ROUNDING).toBe(true)
  setOverscan(100)
  await app.settle()
  let rows = probe.nodes.size
  setOverscan(250)
  await app.settle()
  expect(probe.nodes.size > rows).toBe(true)
  expect(probe.gone.filter((item) => item >= 500 && item < 507)).toEqual([])
  // What the smaller overscan let go is all that is made again.
  expect(probe.mounted.length - count <= 12).toBe(true)
})

test("itemSize gives the rows their size, by row and in the order of the data", async (app) => {
  let [items, setItems] = createSignal(numbers(1000))
  let probe = await mountList(app, {
    items,
    itemSize: (index: number) => 20 + (items()[index]! % 10),
    size: () => 5,
  })
  expect(probe.list.rowBox(10)).toEqual({ start: 245, size: 20, measured: true })
  expect(placeOf(probe, 10)).toBe(245)
  expect(probe.list.size()).toBe(24_500)
  setItems(numbers(1000, 5))
  await app.settle()
  expect(probe.list.rowBox(0).size).toBe(25)
  expect(placeOf(probe, 6)).toBe(25)
  // Nothing is measured, and a jump is there with the first layout.
  probe.list.scrollToIndex(700, { align: "start", behavior: "instant" })
  await app.frame()
  expect(roundsOf(app)).toBe(1)
  expect(placeOf(probe, 705)).toBe(0)
})

test("a change of the data that leaves the mounted rows alone does not run in them", async (app) => {
  let [items, setItems] = createSignal(numbers(1000))
  let calls = 0
  await mountList(app, { items, itemSize: () => (calls++, 40) })
  calls = 0
  setItems(numbers(1001))
  await app.settle()
  // Once for each row of the table, and not for the size of a mounted one.
  expect(calls).toBe(1001)
})

test("state() and initialState: the list is back where it was in its first frame", async (app) => {
  let [on, setOn] = createSignal(true)
  let [items, setItems] = createSignal(numbers(2000))
  let state: VirtualizerState | undefined
  let probe = { nodes: new Map() } as Probe
  let mounts = 0
  await app.mount(() => (
    <Show when={on()}>
      <VirtualList
        each={items()}
        header={<view height={90} />}
        initialState={state}
        scrollRef={(s) => (probe.scroll = s)}
        virtualizerRef={(v) => (probe.list = v)}
        layout={{ width: WIDTH, height: VIEW }}
      >
        {(item: number) => (
          mounts++,
          (
            <view
              ref={(n: { id: number }) => void probe.nodes.set(item, n)}
              height={actual(item)}
            />
          )
        )}
      </VirtualList>
    </Show>
  ))
  await app.settle()
  probe.scroll.scrollTo({ y: 30_000, behavior: "instant" })
  await app.settle()
  let was = frameOf(app, probe)
  state = probe.list.state()
  expect(state.sizes.get(0)).toBe(actual(0))
  let again = async (data: number[]) => {
    setOn(false)
    await app.settle()
    probe.nodes.clear()
    mounts = 0
    setItems(data)
    setOn(true)
    await app.frame()
  }
  await again(items())
  let now = frameOf(app, probe)
  expect(now.stopped).toBe(0)
  for (let [item, { at, size }] of was.rows) {
    if (at + size <= 0 || at >= VIEW) continue
    expect(Math.abs(now.rows.get(item)!.at - at) < 0.5).toBe(true)
  }
  expect(mounts < 30).toBe(true)
  // No row of the top was there on the way.
  expect([...probe.nodes.keys()].every((item) => item > 400)).toBe(true)

  // In a glide the place is the painted one, not the one it heads for.
  probe.scroll.scrollBy({ y: 5000 })
  await app.frame(5)
  was = frameOf(app, probe)
  expect(probe.scroll.offset().y - was.offset > 500).toBe(true)
  state = probe.list.state()
  await again(items())
  now = frameOf(app, probe)
  for (let [item, { at, size }] of was.rows) {
    if (at + size <= 0 || at >= VIEW) continue
    expect(Math.abs(now.rows.get(item)!.at - at) < 0.5).toBe(true)
  }

  // Fewer rows than there were: the end.
  let all = items()
  await again(numbers(100))
  expect(blank(frameOf(app, probe)) < GAP).toBe(true)
  await steps(app, probe, 2)
  expect(Math.abs(placeOf(probe, 99) + actual(99) - VIEW) < 0.5).toBe(true)
  setItems(all)

  // The data comes later.
  await again([])
  await app.settle()
  setItems(numbers(2000))
  await app.settle()
  now = frameOf(app, probe)
  for (let [item, { at, size }] of was.rows) {
    if (at + size <= 0 || at >= VIEW) continue
    expect(Math.abs(now.rows.get(item)!.at - at) < 0.5).toBe(true)
  }
  // Restored once.
  probe.scroll.scrollTo({ y: 0, behavior: "instant" })
  await app.settle()
  setItems(numbers(2100))
  await app.settle()
  expect(probe.scroll.offset().y).toBe(0)
})

test("the sizes of initialState are those of the first data, and not of data that fills the list again", async (app) => {
  let [items, setItems] = createSignal(numbers(1000))
  let { list } = await mountList(app, {
    items,
    initialState: { offset: 0, sizes: new Map([[900, 77]]) },
  })
  expect(list.rowBox(900)).toMatchObject({ size: 77, measured: true })
  setItems([])
  await app.settle()
  setItems(numbers(1000))
  await app.settle()
  expect(list.rowBox(900).measured).toBe(false)
})

test("a list that starts in a view without a height is put back once it has one, and only then", async (app) => {
  let [height, setHeight] = createSignal(0)
  let sizes = new Map(numbers(1000).map((item) => [item, actual(item)]))
  let start = 0
  for (let item = 0; item < 500; item++) start += actual(item)
  let probe = await mountList(app, {
    items: () => numbers(1000),
    initialState: { offset: start, sizes },
    get layout() {
      return { width: WIDTH, height: height(), maxHeight: height() }
    },
  })
  setHeight(VIEW)
  await app.settle()
  expect(Math.abs(placeOf(probe, 500)) < ROUNDING).toBe(true)
  probe.scroll.scrollBy({ y: 1000, behavior: "instant" })
  await app.settle()
  let { y } = probe.scroll.offset()
  setHeight(0)
  await app.settle()
  setHeight(VIEW)
  await app.settle()
  expect(probe.scroll.offset().y).toBe(y)
})

test("a row function that throws shows the boundary, and the list works after a reset", async (app) => {
  let bad = true
  let retry!: () => void
  let list: Virtualizer | undefined
  await app.mount(() => (
    <Errored
      fallback={(_error, reset) => {
        retry = reset
        return <view label="failed" height={10} />
      }}
    >
      <VirtualList
        each={numbers(1000)}
        virtualizerRef={(v) => (list = v)}
        layout={{ width: WIDTH, height: VIEW }}
      >
        {(item: number) => {
          if (bad && item === 60) throw new Error("no row 60")
          return <view label={`row ${item}`} height={actual(item)} />
        }}
      </VirtualList>
    </Errored>
  ))
  await app.settle()
  expect(app.find({ label: "row 0" }).exists).toBe(true)
  list!.scrollToIndex(60, { behavior: "instant" })
  await app.settle()
  expect(app.find({ label: "failed" }).exists).toBe(true)
  bad = false
  retry()
  await app.settle()
  expect(app.find({ label: "failed" }).exists).toBe(false)
  list!.scrollToIndex(60, { behavior: "instant" })
  await app.settle()
  expect(app.find({ label: "row 60" }).exists).toBe(true)
})

test("a list unmounted in a fling leaves nothing running", async (app) => {
  let [on, setOn] = createSignal(true)
  await app.mount(() => (
    <Show when={on()}>
      <VirtualList each={numbers(1000)} layout={{ width: WIDTH, height: VIEW }}>
        {(item: number) => <view height={actual(item)} />}
      </VirtualList>
    </Show>
  ))
  await app.settle()
  await during["in a fling"]!(app, 10)
  await app.frame(2)
  setOn(false)
  await app.settle()
  expect(app.findAll({ kind: "view" }).length).toBe(0)
})

test("a list unmounted in the frame that measures it sets no timer", async (app) => {
  let [on, setOn] = createSignal(true)
  let set = globalThis.setTimeout
  let late = 0
  globalThis.setTimeout = ((...args: Parameters<typeof set>) => {
    if (!untrack(on)) late++
    return set(...args)
  }) as typeof set
  try {
    await app.mount(() => (
      <Show when={on()}>
        <VirtualList each={numbers(1000)} layout={{ width: WIDTH, height: VIEW }}>
          {(item: number) => <view height={actual(item)} onResize={() => void setOn(false)} />}
        </VirtualList>
      </Show>
    ))
    await app.advance(500)
  } finally {
    globalThis.setTimeout = set
  }
  expect(app.findAll({ kind: "view" }).length).toBe(0)
  expect(late).toBe(0)
})

test("nothing is kept of the rows that were scrolled by", async (app) => {
  let probe = await mountList(app, { items: () => numbers(COUNT) })
  // Every map that takes something in from here on.
  let written = new Set<Map<unknown, unknown>>()
  let { set } = Map.prototype
  Map.prototype.set = function (key, value) {
    written.add(this)
    return set.call(this, key, value)
  }
  try {
    for (let i = 0; i < 100; i++) {
      probe.scroll.scrollBy({ y: 500, behavior: "instant" })
      await app.frame()
    }
    await app.settle()
  } finally {
    Map.prototype.set = set
  }
  expect(probe.gone.length > 500).toBe(true)
  expect(written.has(probe.nodes)).toBe(true)
  // A few nodes for each of the rows that are mounted.
  expect(Math.max(...[...written].map((map) => map.size)) < 250).toBe(true)
})

test("a scroll re-runs nothing in the rows, and the ranges tell only what changed", async (app) => {
  let runs = 0
  let made = 0
  let told: Record<string, number> = { rows: 0, mounted: 0, visible: 0 }
  let probe = { nodes: new Map() } as Probe
  let [items, setItems] = createSignal(numbers(1000))
  await app.mount(() => {
    let [list, setList] = createSignal<Virtualizer>()
    for (let name of ["rows", "mounted", "visible"] as const) {
      createEffect(
        () => list()?.[name](),
        () => void told[name]!++,
      )
    }
    return (
      <VirtualList
        each={items()}
        scrollRef={(s) => (probe.scroll = s)}
        virtualizerRef={(v) => {
          probe.list = v
          setList(() => v)
        }}
        layout={{ width: WIDTH, height: VIEW }}
      >
        {(item: number, index) => {
          made++
          return <view height={(runs++, index(), actual(item))} />
        }}
      </VirtualList>
    )
  })
  await app.settle()
  let first = runs
  expect(first).toBe(made)
  // The window is trimmed to its size in the frame after a measurement.
  probe.scroll.scrollTo({ y: 5, behavior: "instant" })
  await app.settle()
  first = runs
  told = { rows: 0, mounted: 0, visible: 0 }
  probe.scroll.scrollTo({ y: 7, behavior: "instant" })
  await app.settle()
  setItems([...items(), 1000])
  await app.settle()
  expect(told).toEqual({ rows: 0, mounted: 0, visible: 0 })
  expect(runs).toBe(first)
  await app.input([{ type: "wheel", x: 10, y: 10, deltaX: 0, deltaY: 3000 }])
  await app.settle()
  // A run for each row, when it was made.
  expect(runs).toBe(made)
})

test("visible() tells of a scroll that mounts nothing", async (app) => {
  let [list, setList] = createSignal<Virtualizer>()
  let told: IndexRange | undefined
  let mounts = 0
  let probe = {} as Probe
  await app.mount(() => {
    createEffect(
      () => list()?.visible(),
      (range) => void (told = range),
    )
    return (
      <VirtualList
        each={numbers(10)}
        scrollRef={(s) => (probe.scroll = s)}
        virtualizerRef={(v) => void setList(() => v)}
        layout={{ width: WIDTH, height: VIEW }}
      >
        {() => {
          mounts++
          return <view height={60} />
        }}
      </VirtualList>
    )
  })
  await app.settle()
  expect(told).toEqual({ start: 0, end: 7 })
  probe.scroll.scrollTo({ y: 130, behavior: "instant" })
  await app.settle()
  expect(mounts).toBe(10)
  expect(told).toEqual({ start: 2, end: 9 })
})

test("a size that is wrong once the list is there is the boundary's", async (app) => {
  let [estimate, setEstimate] = createSignal(50)
  await app.mount(() => (
    <Errored fallback={<view label="failed" height={10} />}>
      <VirtualList
        each={numbers(1000)}
        estimatedItemSize={estimate()}
        layout={{ width: WIDTH, height: VIEW }}
      >
        {(item: number) => <view height={actual(item)} />}
      </VirtualList>
    </Errored>
  ))
  await app.settle()
  setEstimate(-1)
  await app.settle()
  expect(app.find({ label: "failed" }).exists).toBe(true)
})

test("what cannot be right throws", async (app) => {
  let probe = await mountList(app, { items: () => numbers(100) })
  let { list } = probe
  expect(() => list.scrollToIndex(-1)).toThrow(RangeError)
  expect(() => list.scrollToIndex(1.5)).toThrow(RangeError)
  let align = "top" as "start"
  expect(() => list.scrollToIndex(1, { align })).toThrow(TypeError)
  expect(() => list.scrollToIndex(1, { align })).toThrow(
    '"start", "center", "end", "nearest", got top',
  )
  expect(() => list.rowBox(100)).toThrow(RangeError)
  expect(() => list.resized(0, NaN)).toThrow(RangeError)
  expect(() => list.resized(0, -1)).toThrow(RangeError)
  list.scrollToIndex(1000, { behavior: "instant" })
  await app.settle()
  expect(list.visible().end).toBe(100)
})

test("an overscan that is not a size throws", async (app) => {
  let error = await app.mountFails(() => (
    <VirtualList each={numbers(10)} overscan={-1} layout={{ width: WIDTH, height: VIEW }}>
      {(item: number) => <view height={item} />}
    </VirtualList>
  ))
  expect(error.message).toBe("overscan must be a finite number, zero or more, got -1")
})
