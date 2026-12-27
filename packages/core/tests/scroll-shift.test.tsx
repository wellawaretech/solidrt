// createScroll's offset and the view it drives, under every mix of shiftBy,
// scrollTo and scrollBy that one batch can hold: the view heads for the
// offset, a shift alone starts no motion and stops none, and the two agree to
// the last bit at rest. The runtime keeps 32-bit floats, so the values here
// have fractions that a 64-bit sum and a 32-bit sum round apart.

import { test, expect } from "@solidrt/test"
import { createScroll, createSignal, flush, getScrollOffset, onLayout } from "@solidrt/core"
import type { Scroll, ScrollBehavior } from "@solidrt/core"
import type { TestApp } from "@solidrt/test"
import { shiftScroll } from "flux:rendertree"

const VIEWPORT = 100
const CONTENT = 60000
const RANGE = CONTENT - VIEWPORT
const START = 100
const GLIDE = { scrollY: { duration: 500, curve: "ease-out" } } as const
const SPRING = { scrollY: { duration: 400 } } as const
const FRAMES = 60

type Node = { id: number }
type Mounted = { scroll: Scroll; heading(): number; at(): number; inLayout(fn: () => void): void }

/** A list of CONTENT at START, at rest, with the usual motion, withheld for
 * an instant scroll as a skin does. */
async function mounted(
  app: TestApp,
  motion: typeof GLIDE | typeof SPRING,
  content = CONTENT,
  viewport = VIEWPORT,
): Promise<Mounted> {
  let view: Node | undefined
  let inner: Node | undefined
  let scroll!: Scroll
  let next: (() => void) | undefined
  await app.mount(() => {
    scroll = createScroll(
      () => view,
      () => inner,
    )
    onLayout(() => {
      let fn = next
      next = undefined
      fn?.()
    })
    return (
      <view
        ref={(n: Node) => (view = n)}
        width={VIEWPORT}
        height={viewport}
        overflow="hidden"
        transition={scroll.behavior() === "instant" ? undefined : motion}
        scrollY={scroll.offset().y}
      >
        <view ref={(n: Node) => (inner = n)} height={content} flexShrink={0} />
      </view>
    )
  })
  scroll.scrollTo({ y: START, behavior: "instant" })
  await app.frame()
  // Back to the usual motion, with nothing to move.
  scroll.scrollBy({ y: 0 })
  await app.settle()
  return {
    scroll,
    heading: () => shiftScroll(view!.id, 0, 0)!.y,
    at: () => getScrollOffset(view!)!.y,
    // The next round of handlers, ahead of the paint.
    inLayout: (fn) => (next = fn),
  }
}

/** The painted offset of each of the next frames. */
async function trace(app: TestApp, list: Mounted): Promise<number[]> {
  let out: number[] = []
  for (let frame = 0; frame < FRAMES; frame++) {
    await app.frame()
    out.push(list.at())
  }
  return out
}

// One, two and three deltas. A sum in 64 bits lands beside the runtime's: the
// second pair does at the offsets a long fling reaches.
const SHIFTS = [
  [37.3],
  [100, 14.001953126],
  [100, 14.005859374],
  [100, 14.001953126, 0.1],
  [-0.7, 33.33, 14.005859374],
]
// Pixels: what the 32-bit offsets of two runs may differ by at these values.
const F32_SLACK = 0.05

for (let motion of [GLIDE, SPRING]) {
  for (let where of ["an event handler", "a post-layout round"]) {
    test(`shifts from ${where} in one batch leave the fling as it was, ${motion === GLIDE ? "a tween" : "a spring"}`, async (app) => {
      let list = await mounted(app, motion)
      let run = async (deltas: number[]) => {
        list.scroll.scrollTo({ y: START, behavior: "instant" })
        await app.frame()
        list.scroll.scrollTo({ y: 49300 })
        await app.frame(5)
        let shift = () => {
          for (let y of deltas) list.scroll.shiftBy({ y })
        }
        if (where === "an event handler") shift()
        else {
          list.inLayout(shift)
        }
        let offsets = await trace(app, list)
        expect(list.heading()).toBe(list.scroll.offset().y)
        await app.settle()
        expect(list.scroll.position()).toEqual(list.scroll.offset())
        return offsets
      }
      let still = await run([])
      for (let deltas of SHIFTS) {
        let sum = deltas.reduce((a, b) => a + b)
        let shifted = await run(deltas)
        let off = Math.max(...shifted.map((y, k) => Math.abs(y - sum - still[k]!)))
        expect([deltas, off, off < F32_SLACK]).toEqual([deltas, off, true])
      }
    })
  }
}

type Step = ["shift" | "to" | "by", number]
let f32 = Math.fround

// From START: what one batch does, and where the offset ends. The runtime's
// own destination has to be there too, also where the offset ends at the value
// the props wrote last and so write no more.
const MIXES: { steps: Step[]; end: number }[] = [
  { steps: [["shift", 30]], end: 130 },
  {
    steps: [
      ["shift", 30.1],
      ["shift", 0.2],
    ],
    end: f32(f32(START + f32(30.1)) + f32(0.2)),
  },
  {
    steps: [
      ["shift", 30],
      ["shift", -30],
    ],
    end: START,
  },
  {
    steps: [
      ["shift", 30],
      ["to", START],
    ],
    end: START,
  },
  {
    steps: [
      ["shift", 30],
      ["to", 200],
    ],
    end: 200,
  },
  {
    steps: [
      ["shift", 30],
      ["by", -30],
    ],
    end: START,
  },
  {
    steps: [
      ["shift", 30],
      ["by", 10.1],
    ],
    end: f32(140.1),
  },
  {
    steps: [
      ["to", 200],
      ["shift", 30],
    ],
    end: 230,
  },
  {
    steps: [
      ["to", 130],
      ["shift", -30],
    ],
    end: START,
  },
  {
    steps: [
      ["by", 0.1],
      ["shift", 0.2],
    ],
    end: f32(f32(START + 0.1) + 0.2),
  },
  {
    steps: [
      ["by", 30],
      ["shift", 5],
      ["by", -35],
    ],
    end: START,
  },
  {
    steps: [
      ["shift", 7],
      ["to", 50],
      ["shift", 25],
      ["shift", 25],
    ],
    end: START,
  },
  { steps: [["shift", -150]], end: 0 },
  {
    steps: [
      ["shift", -150],
      ["shift", 100],
    ],
    end: START,
  },
  { steps: [["shift", 2 * CONTENT]], end: RANGE },
  {
    steps: [
      ["shift", 2 * CONTENT],
      ["to", START],
    ],
    end: START,
  },
]

for (let behavior of ["auto", "instant"] satisfies ScrollBehavior[]) {
  for (let moving of [false, true]) {
    test(`the view heads for the offset after any mix in one batch: ${behavior}, ${moving ? "in motion" : "at rest"}`, async (app) => {
      let list = await mounted(app, GLIDE)
      let { scroll } = list
      for (let { steps, end } of MIXES) {
        scroll.scrollTo({ y: moving ? START + 400 : START, behavior: "instant" })
        await app.frame()
        scroll.scrollTo({ y: START })
        await app.frame(5)
        expect(list.at() === START).toBe(!moving)
        for (let [step, y] of steps) {
          if (step === "shift") scroll.shiftBy({ y })
          else if (step === "to") scroll.scrollTo({ y, behavior })
          else scroll.scrollBy({ y, behavior })
        }
        await app.frame()
        let jumped = behavior === "instant" && steps.at(-1)![0] !== "shift"
        if (jumped) expect([steps, list.at()]).toEqual([steps, end])
        expect([steps, scroll.offset().y, list.heading()]).toEqual([steps, end, end])
        await app.settle()
        expect([steps, scroll.position().y]).toEqual([steps, end])
      }
    })
  }
}

test("a shift past the end is clamped in its own frame, to the offset the props hold already", async (app) => {
  let viewport: Node | undefined
  let content: Node | undefined
  let scroll!: Scroll
  let shift = 0
  let [height, setHeight] = createSignal(400)
  await app.mount(() => {
    // Ahead of the primitive's own handler, which clamps in the same round.
    onLayout(() => {
      let y = shift
      shift = 0
      if (y !== 0) scroll.shiftBy({ y })
    })
    scroll = createScroll(
      () => viewport,
      () => content,
    )
    return (
      <view
        ref={(n: Node) => (viewport = n)}
        width={VIEWPORT}
        height={VIEWPORT}
        overflow="hidden"
        transition={GLIDE}
        scrollY={scroll.offset().y}
      >
        <view ref={(n: Node) => (content = n)} flexShrink={0}>
          <view height={height()} />
          <view height={800 - height()} />
        </view>
      </view>
    )
  })
  scroll.scrollTo({ y: Infinity })
  await app.settle()
  expect(getScrollOffset(viewport!)!.y).toBe(700)
  shift = 50
  setHeight(410)
  await app.frame()
  expect([shift, scroll.offset().y, shiftScroll(viewport!.id, 0, 0)!.y]).toEqual([0, 700, 700])
})

// The primitive measures and clamps in an onLayout handler of its own, so a
// shift from another one comes ahead of that or behind it. A list of 300 at
// its end (200), with a row at the top that the change is about.
const ROW = 60
const LIST = 300
const END = LIST - VIEWPORT

type RowList = {
  scroll: Scroll
  heading(): number
  at(): number
  setRow(height: number): void
  next: (() => void) | undefined
  rounds: number
}

async function rowList(app: TestApp, order: "ahead of" | "behind"): Promise<RowList> {
  let viewport: Node | undefined
  let content: Node | undefined
  let scroll!: Scroll
  let [row, setRow] = createSignal(ROW)
  let once = () => {
    list.rounds++
    let fn = list.next
    list.next = undefined
    fn?.()
  }
  let list: RowList = {
    get scroll() {
      return scroll
    },
    heading: () => shiftScroll(viewport!.id, 0, 0)!.y,
    at: () => getScrollOffset(viewport!)!.y,
    setRow,
    next: undefined,
    rounds: 0,
  }
  await app.mount(() => {
    if (order === "ahead of") onLayout(once)
    scroll = createScroll(
      () => viewport,
      () => content,
    )
    if (order === "behind") onLayout(once)
    return (
      <view
        ref={(n: Node) => (viewport = n)}
        width={VIEWPORT}
        height={VIEWPORT}
        overflow="hidden"
        transition={GLIDE}
        scrollY={scroll.offset().y}
      >
        <view ref={(n: Node) => (content = n)} flexShrink={0}>
          <view height={row()} />
          <view height={LIST - ROW} />
        </view>
      </view>
    )
  })
  scroll.scrollTo({ y: Infinity })
  await app.settle()
  expect(list.at()).toBe(END)
  list.rounds = 0
  return list
}

for (let order of ["ahead of", "behind"] as const) {
  test(`a shift ${order} the measurement is clamped to the range of its frame`, async (app) => {
    let list = await rowList(app, order)
    // The row grows by 10 and the shift takes 50.
    list.next = () => list.scroll.shiftBy({ y: 50 })
    list.setRow(ROW + 10)
    await app.frame()
    expect([list.next, list.scroll.offset().y, list.heading()]).toEqual([
      undefined,
      END + 10,
      END + 10,
    ])
    // One more, whose measurement clamps.
    expect(list.rounds).toBe(2)
    await app.settle()
    expect([list.at(), list.scroll.range().y]).toEqual([END + 10, END + 10])
  })

  for (let flushed of [false, true]) {
    test(`a row that shrinks at the end takes its shift ${order} the measurement${flushed ? ", after a flush" : ""}, and nothing moves`, async (app) => {
      let list = await rowList(app, order)
      // Shifted to where it is, so that the last shift left it at the end.
      list.scroll.shiftBy({ y: -1 })
      list.scroll.shiftBy({ y: 1 })
      // The clamp to the new end is the same correction: not made twice.
      list.next = () => {
        if (flushed) flush()
        list.scroll.shiftBy({ y: -25 })
        list.scroll.shiftBy({ y: -15 })
      }
      list.setRow(ROW - 40)
      await app.frame()
      expect([list.next, list.scroll.offset().y, list.heading()]).toEqual([
        undefined,
        END - 40,
        END - 40,
      ])
      expect(list.rounds).toBe(1)
      if (!flushed) expect(list.at()).toBe(END - 40)
      await app.settle()
      expect(list.at()).toBe(END - 40)
    })
  }

  test(`a shift ${order} the measurement for a row that the same handler makes larger is not cut short`, async (app) => {
    let list = await rowList(app, order)
    list.next = () => {
      list.setRow(ROW + 50)
      list.scroll.shiftBy({ y: 40 })
    }
    list.setRow(ROW + 10)
    await app.frame()
    expect([list.next, list.scroll.offset().y, list.heading(), list.at()]).toEqual([
      undefined,
      END + 40,
      END + 40,
      END + 40,
    ])
  })
}

test("a scroll behind the measurement counts from the clamped offset, and a shift behind that from the scroll", async (app) => {
  let list = await rowList(app, "behind")
  list.next = () => {
    list.scroll.scrollBy({ y: -30 })
    list.scroll.shiftBy({ y: -5 })
  }
  list.setRow(ROW - 40)
  await app.frame()
  expect([list.scroll.offset().y, list.heading()]).toEqual([END - 75, END - 75])
})

test("a shift after a flush without a frame counts from the offset, not from the shift that a scroll took back", async (app) => {
  let list = await mounted(app, GLIDE)
  list.scroll.shiftBy({ y: 30 })
  list.scroll.scrollTo({ y: START })
  flush()
  list.scroll.shiftBy({ y: 5 })
  await app.settle()
  expect([list.scroll.offset().y, list.at()]).toEqual([START + 5, START + 5])
})

test("an instant scroll to where a glide is heading arrives at once", async (app) => {
  let list = await mounted(app, GLIDE)
  list.scroll.scrollTo({ y: 500 })
  await app.frame(5)
  expect(list.at()).toBeLessThan(500)
  list.scroll.scrollTo({ y: 500, behavior: "instant" })
  await app.frame()
  expect(list.at()).toBe(500)
})

test("the offset, the range and the painted offset agree at rest, whatever the sizes", async (app) => {
  let list = await mounted(app, GLIDE, 1000.3, 100.1)
  for (let y of [33.3, 0.1, 777.7777]) {
    list.scroll.scrollTo({ y })
    await app.settle()
    expect(list.scroll.offset()).toEqual(list.scroll.position())
    expect(list.scroll.offset().y).toBe(f32(y))
  }
  list.scroll.scrollTo({ y: Infinity })
  await app.settle()
  expect(list.scroll.offset()).toEqual(list.scroll.range())
  expect(list.scroll.position()).toEqual(list.scroll.range())
})

test("NaN is refused, and leaves the offset alone", async (app) => {
  let list = await mounted(app, GLIDE)
  let { scroll } = list
  expect(() => scroll.scrollTo({ y: NaN })).toThrow("scrollTo: x and y must be numbers, got 0, NaN")
  expect(() => scroll.scrollBy({ x: NaN })).toThrow(
    "scrollBy: x and y must be numbers, got NaN, 100",
  )
  expect(() => scroll.shiftBy({ y: NaN })).toThrow(
    "shiftBy: the delta must be finite numbers, got 0, NaN",
  )
  expect(() => scroll.shiftBy({ y: Infinity })).toThrow(
    "shiftBy: the delta must be finite numbers, got 0, Infinity",
  )
  await app.settle()
  expect([scroll.offset().y, list.heading(), list.at()]).toEqual([START, START, START])
})
