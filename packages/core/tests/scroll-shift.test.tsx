// createScroll's offset and the view it drives, under every mix of shiftBy,
// scrollTo and scrollBy that one batch can hold: the view heads for the
// offset, a shift alone starts no motion and stops none, and the two agree to
// the last bit at rest. The runtime keeps 32-bit floats, so the values here
// have fractions that a 64-bit sum and a 32-bit sum round apart.

import { test, expect } from "@solidrt/test"
import {
  createScroll,
  createSignal,
  flush,
  getScrollOffset,
  onLayout,
  untrack,
} from "@solidrt/core"
import type { Scroll, ScrollBehavior } from "@solidrt/core"
import type { TestApp } from "@solidrt/test"
import { shiftScroll } from "flux:rendertree"

const VIEWPORT = 100
const CONTENT = 60000
const RANGE = CONTENT - VIEWPORT
const START = 100
const GLIDE = { scrollY: { duration: 500, curve: "ease-out" } } as const
const SPRING = { scrollY: { duration: 400 } } as const
const TIMED_X = { scrollX: { duration: 500, curve: "ease-out" } } as const
const TIMED = {
  scrollX: { duration: 500, curve: "ease-out" },
  scrollY: { duration: 500, curve: "ease-out" },
} as const
const FRAMES = 60
// How far a spring that is aimed again at the same place may be off, px: it
// takes a few frames more to call itself at rest.
const GLIDE_DRIFT = 2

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

const SHORT = 150
const LONG = 5000

// A scroller of content that is short in the first round of a frame and long
// in the next one, as content is that measures itself when it is mounted.
async function remeasuring(app: TestApp, motion?: typeof GLIDE | typeof SPRING) {
  let view: Node | undefined
  let inner: Node | undefined
  let scroll!: Scroll
  let [height, setHeight] = createSignal(LONG)
  let onShort: (() => void) | undefined
  await app.mount(() => {
    scroll = createScroll(
      () => view,
      () => inner,
    )
    onLayout(() => {
      if (!onShort || untrack(height) !== SHORT) return
      onShort()
      onShort = undefined
      setHeight(LONG)
    })
    return (
      <view
        ref={(n: Node) => (view = n)}
        width={VIEWPORT}
        height={VIEWPORT}
        overflow="hidden"
        transition={scroll.behavior() === "instant" ? undefined : motion}
        scrollY={scroll.offset().y}
      >
        <view ref={(n: Node) => (inner = n)} height={height()} flexShrink={0} />
      </view>
    )
  })
  await app.frame()
  return {
    scroll,
    end: SHORT - VIEWPORT,
    /** One frame in which the content is short first; `fn` runs in that round. */
    remeasure: async (fn: () => void = () => {}) => {
      onShort = fn
      setHeight(SHORT)
      await app.frame()
    },
    shorten: async () => {
      setHeight(SHORT)
      await app.frame()
    },
    lengthen: async () => {
      setHeight(LONG)
      await app.frame()
    },
  }
}

test("content that is short in one round of a frame only leaves the offset", async (app) => {
  let { scroll, remeasure } = await remeasuring(app)
  scroll.scrollTo({ y: 700 })
  await app.frame()
  for (let i = 0; i < 2; i++) {
    await remeasure()
    expect(scroll.offset().y).toBe(700)
    expect(scroll.position().y).toBe(700)
  }
  // A shift of the same frame counts from the offset before the cut.
  await remeasure(() => scroll.shiftBy({ y: 40 }))
  expect(scroll.offset().y).toBe(740)
  // A scroll of the same frame is where the app wants to be.
  await remeasure(() => scroll.scrollTo({ y: 20 }))
  expect(scroll.offset().y).toBe(20)
})

test("content that stays short cuts the offset for good", async (app) => {
  let { scroll, end, shorten, lengthen } = await remeasuring(app)
  // Twice: the first cut has to be over before the second one is made.
  for (let i = 0; i < 2; i++) {
    scroll.scrollTo({ y: 700 })
    await app.frame()
    await shorten()
    expect(scroll.offset().y).toBe(end)
    await lengthen()
    expect(scroll.offset().y).toBe(end)
  }
})

test("a glide goes on when the content is short in one round", async (app) => {
  let { scroll, remeasure } = await remeasuring(app, SPRING)
  let path = async (each: (frame: number) => Promise<unknown>) => {
    scroll.scrollTo({ y: 0, behavior: "instant" })
    await app.settle()
    scroll.scrollTo({ y: 2000 })
    let at: number[] = []
    for (let i = 0; i < FRAMES; i++) {
      await each(i)
      at.push(scroll.position().y)
    }
    return at
  }
  let plain = await path(() => app.frame())
  let cut = await path((i) => (i === 5 ? remeasure() : app.frame()))
  cut.forEach((y, i) => expect(Math.abs(y - plain[i]!)).toBeLessThan(GLIDE_DRIFT))
})

/** One layout round of a frame: the content's size in it, LONG where it is
 * left out, and what runs in it, ahead of the scroller's own handler and
 * behind it. */
type Round = { width?: number; height?: number; ahead?: () => void; fn?: () => void }

// A scroller of both axes whose content takes another size in each layout
// round of a frame.
async function resizing(app: TestApp, motion?: typeof TIMED_X | typeof TIMED) {
  let view: Node | undefined
  let inner: Node | undefined
  let scroll!: Scroll
  let sizeOf = ({ width = CONTENT, height = LONG }: Round) => ({ width, height })
  let [size, setSize] = createSignal(sizeOf({}))
  let rounds: Round[] = []
  await app.mount(() => {
    onLayout(() => rounds[0]?.ahead?.())
    scroll = createScroll(
      () => view,
      () => inner,
      { axis: "both" },
    )
    onLayout(() => {
      rounds.shift()?.fn?.()
      if (rounds[0]) setSize(sizeOf(rounds[0]))
    })
    return (
      <view
        ref={(n: Node) => (view = n)}
        width={VIEWPORT}
        height={VIEWPORT}
        overflow="hidden"
        transition={scroll.behavior() === "instant" ? undefined : motion}
        scrollX={scroll.offset().x}
        scrollY={scroll.offset().y}
      >
        <view
          ref={(n: Node) => (inner = n)}
          width={size().width}
          height={size().height}
          flexShrink={0}
        />
      </view>
    )
  })
  await app.frame()
  /** One frame with these rounds. */
  let frameOf = async (...list: Round[]) => {
    rounds = list
    setSize(sizeOf(list[0]!))
    await app.frame()
    expect(rounds).toEqual([])
  }
  return {
    scroll,
    frameOf,
    /** One frame in which the content is short on y first; `fn` runs then. */
    remeasure: (fn: () => void) => frameOf({ height: SHORT, fn }, {}),
    /** The offset that `rounds` leave of one at `from`, in long content. */
    after: async (from: { x: number; y: number }, ...list: Round[]) => {
      setSize(sizeOf({}))
      await app.frame()
      scroll.scrollTo({ ...from, behavior: "instant" })
      await app.frame()
      await frameOf(...list)
      return scroll.offset()
    },
  }
}

test("a scroll in the round of a cut leaves the axis it does not name", async (app) => {
  let { scroll, after } = await resizing(app)
  let from = { x: 300, y: 700 }
  let cutY = (fn: () => void) => after(from, { height: SHORT, fn }, {})
  expect(await cutY(() => scroll.scrollTo({ x: 10 }))).toEqual({ x: 10, y: 700 })
  expect(await cutY(() => scroll.scrollTo({ y: 20 }))).toEqual({ x: 300, y: 20 })
  expect(await cutY(() => scroll.scrollBy({ x: 5 }))).toEqual({ x: 305, y: 700 })
  expect(await cutY(() => scroll.scrollBy({ y: 10 }))).toEqual({ x: 300, y: 710 })
  expect(await cutY(() => scroll.shiftBy({ x: 5 }))).toEqual({ x: 305, y: 700 })
  let cutX = (fn: () => void) => after(from, { width: SHORT, fn }, {})
  expect(await cutX(() => scroll.scrollTo({ x: 20 }))).toEqual({ x: 20, y: 700 })
  expect(await cutX(() => scroll.scrollTo({ y: 20 }))).toEqual({ x: 300, y: 20 })
  expect(await cutX(() => scroll.scrollBy({ x: -10, y: 3 }))).toEqual({ x: 290, y: 703 })
  expect(await cutX(() => scroll.shiftBy({ x: 5, y: 3 }))).toEqual({ x: 305, y: 703 })
})

test("a scroll or a shift after a cut that stays counts from what is left", async (app) => {
  let { scroll, end, shorten, lengthen } = await remeasuring(app)
  let cutFrom700 = async () => {
    await lengthen()
    scroll.scrollTo({ y: 700 })
    await app.settle()
    await shorten()
    expect(scroll.offset().y).toBe(end)
  }
  await cutFrom700()
  scroll.scrollBy({ y: -10 })
  scroll.scrollBy({ y: -10 })
  expect((await app.frame(), scroll.offset().y)).toBe(end - 20)
  await cutFrom700()
  scroll.shiftBy({ y: -10 })
  expect((await app.frame(), scroll.offset().y)).toBe(end - 10)
  // As without a cut: the scroll counts from where the shift went.
  await cutFrom700()
  scroll.shiftBy({ y: 30 })
  scroll.scrollBy({ y: -40 })
  expect((await app.frame(), scroll.offset().y)).toBe(end - 10)
  await cutFrom700()
  scroll.scrollBy({ y: Infinity })
  scroll.scrollBy({ y: -Infinity })
  expect((await app.frame(), scroll.offset().y)).toBe(0)
})

test("a scroll in the round of a cut counts from what the last round leaves", async (app) => {
  let { scroll, after } = await resizing(app)
  let from = { x: 300, y: 700 }
  let fn = () => {
    scroll.scrollBy({ y: 80 })
    scroll.scrollBy({ y: -10 })
  }
  // Still short, a bit longer, long again, and long for one round only.
  expect(await after(from, { height: SHORT, fn })).toEqual({ x: 300, y: 40 })
  expect(await after(from, { height: SHORT, fn }, { height: 160 })).toEqual({ x: 300, y: 50 })
  expect(await after(from, { height: SHORT, fn }, {})).toEqual({ x: 300, y: 770 })
  expect(await after(from, { height: SHORT, fn }, {}, { height: 250 })).toEqual({ x: 300, y: 140 })
})

test("a shift behind the clamp counts once, when another round follows", async (app) => {
  let { scroll, after } = await resizing(app)
  let fn = () => scroll.shiftBy({ y: -20 })
  let end = LONG - VIEWPORT
  expect(await after({ x: 0, y: end }, { height: LONG - 20, fn }, { height: LONG - 21 })).toEqual({
    x: 0,
    y: end - 21,
  })
})

test("a shift and then a scroll in the round of a cut both count", async (app) => {
  let { scroll, after } = await resizing(app)
  let from = { x: 300, y: 700 }
  let fn = () => {
    scroll.shiftBy({ y: 40 })
    scroll.scrollBy({ y: -10 })
  }
  // The scroll counts from the end of the short content, the shift does not.
  expect(await after(from, { height: SHORT, fn })).toEqual({ x: 300, y: 40 })
  expect(await after(from, { height: SHORT, fn }, {})).toEqual({ x: 300, y: 730 })
  // The other way round, with a round in between that is short too.
  let back = () => {
    scroll.scrollBy({ y: -10 })
    scroll.shiftBy({ y: 40 })
  }
  expect(await after(from, { height: SHORT, fn: back }, { height: 160 }, {})).toEqual({
    x: 300,
    y: 730,
  })
})

test("a shift in the round after a cut, ahead of the measurement, counts from before the cut", async (app) => {
  let { scroll, after } = await resizing(app)
  let ahead = () => scroll.shiftBy({ y: 40 })
  expect(await after({ x: 300, y: 700 }, { height: SHORT }, { ahead })).toEqual({ x: 300, y: 740 })
})

test("a scroll leaves a shift of the other axis for content that the next round lays out", async (app) => {
  let { scroll, after } = await resizing(app)
  let end = LONG - VIEWPORT
  let grow = (scrollX: () => void) =>
    after(
      { x: 300, y: end },
      {
        height: LONG + 1,
        fn: () => {
          scroll.shiftBy({ y: 50 })
          scrollX()
        },
      },
      { height: LONG + 60 },
    )
  expect(await grow(() => scroll.scrollTo({ x: 10 }))).toEqual({ x: 10, y: end + 50 })
  expect(await grow(() => scroll.scrollBy({ x: 10 }))).toEqual({ x: 310, y: end + 50 })
})

test("a shift in the round of a cut does not start the motion of the other axis again", async (app) => {
  let { scroll, remeasure } = await resizing(app, TIMED_X)
  // The frames a glide on x takes with two shifts in one of them. Far out and
  // with fractions, a 64-bit and a 32-bit sum of them round apart.
  let frames = async (
    to: number,
    frame: (fn: () => void) => Promise<unknown>,
    deltas: number[],
  ) => {
    scroll.scrollTo({ x: 0, y: 700, behavior: "instant" })
    await app.settle()
    scroll.scrollTo({ x: to })
    await app.frame(6)
    await frame(() => deltas.forEach((x) => scroll.shiftBy({ x })))
    let count = 0
    for (let last = NaN; scroll.position().x !== last; count++) {
      last = scroll.position().x
      await app.frame()
    }
    return count
  }
  let plain = async (fn: () => void) => (fn(), await app.frame())
  for (let i = 0; i < 12; i++) {
    let to = 20000 + i * 2137.77
    let deltas = [11.13 + i * 3.71, 47.9 - i * 2.93]
    expect(await frames(to, remeasure, deltas)).toBe(await frames(to, plain, deltas))
  }
})

// The rules of a cut hold on either axis: each case runs along x and along y.
for (let axis of ["x", "y"] as const) {
  let across = axis === "x" ? "y" : "x"
  let along = (at: number) => ({ [axis]: at })
  let short = (size = SHORT) => (axis === "x" ? { width: size } : { height: size })

  test(`a cut that stays is over with its frame, along ${axis}`, async (app) => {
    let { scroll, frameOf, after } = await resizing(app)
    let end = SHORT - VIEWPORT
    // Twice: the first cut has to be over before the second one is made.
    for (let i = 0; i < 2; i++) {
      expect((await after({ x: 700, y: 700 }, short()))[axis]).toBe(end)
      // One batch: the scroll counts from where the shift went, not from 700.
      scroll.shiftBy(along(30))
      scroll.scrollBy(along(-40))
      expect((await app.frame(), scroll.offset()[axis])).toBe(end - 10)
      scroll.shiftBy(along(-10))
      expect((await app.frame(), scroll.offset()[axis])).toBe(end - 20)
      await frameOf({})
      expect(scroll.offset()[axis]).toBe(end - 20)
    }
  })

  test(`what moves a cut offset counts from before the cut, along ${axis}`, async (app) => {
    let { scroll, after } = await resizing(app)
    let from = { x: 700, y: 700 }
    let left = async (fn: () => void, ...rounds: Round[]) =>
      (await after(from, { ...short(), fn }, ...rounds))[axis]
    let shiftThenScroll = () => {
      scroll.shiftBy(along(40))
      scroll.scrollBy(along(-10))
    }
    expect(await left(shiftThenScroll)).toBe(40)
    expect(await left(shiftThenScroll, {})).toBe(730)
    let scrollThenShift = () => {
      scroll.scrollBy(along(-10))
      scroll.shiftBy(along(40))
    }
    expect(await left(scrollThenShift, short(160), {})).toBe(730)
    // The start of the content stops each move where it stops the view.
    let scrollPastStart = () => {
      scroll.scrollBy(along(-1000))
      scroll.shiftBy(along(5))
    }
    expect(await left(scrollPastStart, {})).toBe(5)
    let shiftPastStart = () => {
      scroll.shiftBy(along(-1000))
      scroll.shiftBy(along(30))
    }
    expect(await left(shiftPastStart, {})).toBe(30)
  })

  test(`a shift in the round of a cut leaves the view in the range, along ${axis}`, async (app) => {
    let { scroll, after } = await resizing(app)
    let end = SHORT - VIEWPORT
    let laidOut: number[] = []
    let shift = () => scroll.shiftBy(along(-20))
    let look = () => void laidOut.push(scroll.position()[axis])
    let from = { x: 700, y: 700 }
    // Past the range of the round there is nothing to show, and the next round
    // may be the last one that the frame has.
    let longer = { ...short(SHORT + 1), fn: look }
    expect((await after(from, { ...short(), fn: shift }, longer))[axis]).toBe(end + 1)
    expect(laidOut).toEqual([end])
    // What the clamp takes is not lost for a round with longer content.
    expect((await after(from, { ...short(), fn: shift }, {}))[axis]).toBe(680)
  })

  test(`a scroll across leaves a shift for content still to come, along ${axis}`, async (app) => {
    let { scroll, frameOf } = await resizing(app)
    await frameOf(short(1000))
    scroll.scrollTo(along(900))
    await app.frame()
    let fn = () => {
      scroll.shiftBy(along(50))
      scroll.scrollBy({ [across]: 10 })
    }
    await frameOf({ ...short(1001), fn }, short(1060))
    expect(scroll.offset()[axis]).toBe(950)
  })

  test(`shifts in the round of a cut leave a timed glide as it was, along ${axis}`, async (app) => {
    let { scroll, frameOf } = await resizing(app, TIMED)
    let path = async (
      to: number,
      deltas: number[],
      frame: (fn: () => void) => Promise<unknown>,
    ) => {
      scroll.scrollTo({ x: 700, y: 700, behavior: "instant" })
      await app.settle()
      scroll.scrollTo(along(to))
      await app.frame(6)
      await frame(() => deltas.forEach((by) => scroll.shiftBy(along(by))))
      let at: number[] = []
      for (let i = 0; i < 8; i++) {
        at.push(scroll.position()[axis])
        await app.frame()
      }
      return at
    }
    let same = (a: number[], b: number[]) =>
      a.forEach((at, i) => expect(Math.abs(at - b[i]!)).toBeLessThan(F32_SLACK))
    let plain = async (fn: () => void) => (fn(), await app.frame())
    let cut = (size: Round) => (fn: () => void) => frameOf({ ...size, fn }, {})
    for (let i = 0; i < 24; i++) {
      let to = 3000 + i * 61.77
      let deltas = [11.13 + i * 1.71, 47.9 - i * 1.93]
      same(await path(to, deltas, cut(short())), await path(to, deltas, plain))
    }
    // A sum that a 64-bit and a 32-bit addition round apart, with the cut on either axis.
    let other = axis === "x" ? { height: SHORT } : { width: SHORT }
    let [to, by] = [3001.4085771988184, 32.72033871511013]
    let straight = await path(to, [by], plain)
    same(await path(to, [by], cut(other)), straight)
    same(await path(to, [by], cut(short())), straight)
  })
}
