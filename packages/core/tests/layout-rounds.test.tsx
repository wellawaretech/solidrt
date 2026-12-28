// onResize, onScroll and the post-layout rounds: after the layout pass the
// runtime reports the sizes and the scroll offsets that changed, runs the
// onLayout handlers, and lays out and reports again while they change
// something, so that measurements that depend on each other settle in the
// frame they start in. The bound on the rounds is lattice's.

import { test, expect } from "@solidrt/test"
import type { TestApp } from "@solidrt/test"
import {
  createSignal,
  flush,
  For,
  getLayoutBox,
  getScrollOffset,
  onBeforeRender,
  onCleanup,
  onLayout,
  Show,
} from "@solidrt/core"
import type { BoxResizeEvent, ScrollOffset } from "@solidrt/core"
import { render } from "flux:rendertree"
// Not of the package's surface: the virtualizer is its one reader.
import { isLastLayoutRound } from "../src/window.ts"

// Lattice's bound (POST_LAYOUT_ROUNDS).
const ROUNDS = 4
const WIDTH = 100

type Node = { id: number }

/** The rounds of the last frame that rebuilt, and whether it was stopped. */
function lastRounds(app: TestApp): { rounds: number; stopped: number } {
  let { window } = app.stats({ windowFrames: 1 }) as {
    window: {
      postLayoutRoundsMax: number
      postLayoutStopped: number
      worst: { postLayoutRounds: number }
    }
  }
  // A window of one frame: that frame is its worst.
  expect(window.worst.postLayoutRounds).toBe(window.postLayoutRoundsMax)
  return { rounds: window.postLayoutRoundsMax, stopped: window.postLayoutStopped }
}

/** Collects what `console.error` is given while `body` runs. */
async function errorsOf(body: () => Promise<void>): Promise<string[]> {
  let lines: string[] = []
  let error = console.error
  console.error = (...args: unknown[]) => void lines.push(args.map(String).join(" "))
  try {
    await body()
  } finally {
    console.error = error
  }
  return lines
}

// ---- onResize ----

test("onResize fires at the first layout and on a change of size, not on a move or a transform", async (app) => {
  let sizes: BoxResizeEvent[] = []
  let [height, setHeight] = createSignal(20)
  let [above, setAbove] = createSignal(10)
  let [scale, setScale] = createSignal(2)
  let node: Node | undefined
  await app.mount(() => (
    <view width={WIDTH}>
      <view height={above()} />
      <view
        ref={(n: Node) => (node = n)}
        height={height()}
        scale={scale()}
        onResize={(e) => sizes.push(e)}
      />
    </view>
  ))
  expect(sizes).toEqual([{ width: WIDTH, height: 20 }])
  setAbove(30)
  await app.frame()
  expect(getLayoutBox(node!)!.y).toBe(30)
  setScale(3)
  await app.frame()
  expect(sizes.length).toBe(1)
  setHeight(25)
  await app.frame()
  expect(sizes.slice(1)).toEqual([{ width: WIDTH, height: 25 }])
  await app.frame(3)
  expect(sizes.length).toBe(2)
})

test("onResize is there for every laid-out element and for the window", async (app) => {
  let texts: BoxResizeEvent[] = []
  let windows: BoxResizeEvent[] = []
  let rects: BoxResizeEvent[] = []
  let [value, setValue] = createSignal("a")
  let text: Node | undefined
  await app.mount(() => (
    <window onResize={(e) => windows.push(e)} alignItems="flex-start">
      <text ref={(n: Node) => (text = n)} onResize={(e) => texts.push(e)}>
        {value()}
      </text>
      <rect width={7} height={8} onResize={(e) => rects.push(e)} />
    </window>
  ))
  expect(windows.length).toBe(1)
  expect(rects).toEqual([{ width: 7, height: 8 }])
  setValue("a longer text")
  await app.frame()
  expect(texts.length).toBe(2)
  expect(texts[1]!.width).toBeGreaterThan(texts[0]!.width)
  let box = getLayoutBox(text!)!
  expect(texts[1]).toEqual({ width: box.width, height: box.height })
})

test("a hidden element reports nothing, and on the way back only another size", async (app) => {
  let sizes: number[] = []
  let [shown, setShown] = createSignal(true)
  let [height, setHeight] = createSignal(20)
  await app.mount(() => (
    <view width={WIDTH} display={shown() ? "flex" : "none"}>
      <view height={height()} onResize={(e) => sizes.push(e.height)} />
    </view>
  ))
  setShown(false)
  await app.frame(2)
  setShown(true)
  await app.frame(2)
  expect(sizes).toEqual([20])
  setShown(false)
  setHeight(30)
  await app.frame(2)
  expect(sizes).toEqual([20])
  setShown(true)
  await app.frame()
  expect(sizes).toEqual([20, 30])
})

// ---- The rounds ----

test("a chain of three sizes that depend on each other lands in one frame", async (app) => {
  let [first, setFirst] = createSignal(10)
  let [second, setSecond] = createSignal(0)
  let [third, setThird] = createSignal(0)
  let [last, setLast] = createSignal(0)
  let node: Node | undefined
  // No onLayout here: the flush of what onResize writes needs none.
  await app.mount(() => (
    <view width={WIDTH}>
      <view height={first()} onResize={(e) => setSecond(e.height + 1)} />
      <view height={second()} onResize={(e) => setThird(e.height + 1)} />
      <view height={third()} onResize={(e) => setLast(e.height + 1)} />
      <view ref={(n: Node) => (node = n)} height={last()} />
    </view>
  ))
  expect(getLayoutBox(node!)!.height).toBe(13)
  setFirst(50)
  await app.frame()
  expect(getLayoutBox(node!)!.height).toBe(53)
  expect(lastRounds(app)).toEqual({ rounds: 4, stopped: 0 })
})

test("handlers that change nothing run once per frame, and one that settles runs until it has", async (app) => {
  let runs = 0
  let [height, setHeight] = createSignal(10)
  let [follow, setFollow] = createSignal(0)
  let [color, setColor] = createSignal("red")
  let source: Node | undefined
  await app.mount(() => {
    onLayout(() => {
      runs++
      setFollow(getLayoutBox(source!)!.height)
    })
    return (
      <view width={WIDTH}>
        <view ref={(n: Node) => (source = n)} height={height()} />
        <rect width={5} height={follow()} color={color()} />
      </view>
    )
  })
  runs = 0
  setColor("blue")
  await app.frame()
  expect(runs).toBe(1)
  expect(lastRounds(app)).toEqual({ rounds: 1, stopped: 0 })
  setHeight(20)
  await app.frame()
  expect(runs).toBe(3)
  expect(lastRounds(app)).toEqual({ rounds: 2, stopped: 0 })
})

test("a handler that never settles stops at the bound, the frame paints, and the next frame goes on", async (app) => {
  let runs = 0
  let last: boolean[] = []
  let [height, setHeight] = createSignal(10)
  let [on, setOn] = createSignal(false)
  let box = app.ref()
  await app.mount(() => {
    onLayout(() => {
      if (!on()) return
      runs++
      last.push(isLastLayoutRound())
      setHeight((h) => h + 1)
    })
    return (
      <view width={WIDTH}>
        <rect ref={box} width={10} height={height()} color="#ff0000" />
      </view>
    )
  })
  // A new row to draw starts it; from then on nothing but the bound's own
  // carry-over brings the handlers back.
  setOn(true)
  setHeight(11)
  await app.frame()
  expect(runs).toBe(ROUNDS)
  expect(lastRounds(app)).toEqual({ rounds: ROUNDS, stopped: 1 })
  expect(box.box.height).toBe(11 + ROUNDS)
  // The handlers are told which round that is.
  expect(last).toEqual([false, false, false, true])
  expect(isLastLayoutRound()).toBe(false)
  await app.frame()
  expect(runs).toBe(2 * ROUNDS)
  expect(box.box.height).toBe(11 + 2 * ROUNDS)
  await expect(app.settle({ maxMs: 200 })).rejects.toThrow("round bound")
  setOn(false)
  await app.settle()
  let settled = runs
  await app.frame(3)
  expect(runs).toBe(settled)
  let { width, height: tall } = await app.painted(box)
  expect([width > 0, tall > 0]).toEqual([true, true])
})

test("a chain longer than the bound goes on in the next frame, with nothing written in between", async (app) => {
  let heights = Array.from({ length: ROUNDS + 2 }, () => createSignal(0))
  let last = heights.length - 1
  let told: number[] = []
  await app.mount(() => (
    <view width={WIDTH}>
      {heights.map(([height], k) => (
        <view
          height={height()}
          onResize={(e) => {
            if (k === last) told.push(e.height)
            else heights[k + 1]![1](e.height + 1)
          }}
        />
      ))}
    </view>
  ))
  await app.settle()
  told.length = 0
  heights[0]![1](50)
  await app.frame()
  expect([told, lastRounds(app)]).toEqual([[], { rounds: ROUNDS, stopped: 1 }])
  // The runtime asks for the frame that goes on by itself, and that frame
  // lays out although nothing was written since: settle runs only what is
  // asked for.
  await app.settle()
  expect([told, lastRounds(app)]).toEqual([[50 + last], { rounds: 2, stopped: 0 }])
})

test("a frame drawn by the direct render export leaves its reports to the next frame", async (app) => {
  let told: number[] = []
  let [height, setHeight] = createSignal(10)
  let box = app.ref()
  await app.mount(() => (
    <view width={WIDTH}>
      <view ref={box} height={height()} onResize={(e) => told.push(e.height)} />
    </view>
  ))
  await app.settle()
  told.length = 0
  setHeight(20)
  flush()
  render()
  expect([box.box.height, told]).toEqual([20, []])
  await app.settle()
  expect(told).toEqual([20])

  // Drawn three times, the last two from the list the first retained: the
  // frame that reports is still asked for.
  setHeight(25)
  flush()
  for (let k = 0; k < 3; k++) render()
  expect(told).toEqual([20])
  await app.settle()
  expect(told).toEqual([20, 25])

  // A write ahead of each: the frame is asked for under one reason.
  for (let to of [30, 40, 50]) {
    setHeight(to)
    flush()
    render()
  }
  let reasons = await app.settle({ maxMs: 0 }).then(
    () => "none",
    (e: unknown) => String(e),
  )
  expect(reasons.split("a size or scroll offset to report").length - 1).toBe(1)
  await app.settle()
  expect(told).toEqual([20, 25, 50])
})

test("the publish pass runs after every round", async (app) => {
  let order: string[] = []
  let [height, setHeight] = createSignal(10)
  let [follow, setFollow] = createSignal(0)
  await app.mount(() => {
    onBeforeRender(() => void order.push("publish"), { publish: true })
    onLayout(() => void order.push("layout"))
    return (
      <view width={WIDTH}>
        <view
          height={height()}
          onResize={(e) => {
            order.push("resize")
            setFollow(e.height)
          }}
        />
        <view height={follow()} />
      </view>
    )
  })
  order.length = 0
  setHeight(20)
  await app.frame()
  expect(order).toEqual(["publish", "resize", "layout", "publish", "layout", "publish"])
})

test("a size on its way to a new layout reports every step and never reaches the bound", async (app) => {
  let sizes: number[] = []
  let stopped = 0
  let [height, setHeight] = createSignal(40)
  await app.mount(() => (
    <view width={WIDTH}>
      <view height={height()} transition={{ layout: { duration: 100, curve: "linear" } }}>
        <view height="100%" onResize={(e) => sizes.push(e.height)} />
      </view>
    </view>
  ))
  setHeight(80)
  for (let i = 0; i < 10; i++) {
    await app.frame()
    stopped += lastRounds(app).stopped
  }
  await app.settle()
  expect(stopped).toBe(0)
  expect(sizes.length).toBeGreaterThan(3)
  expect(sizes).toEqual([...sizes].sort((a, b) => a - b))
  expect(sizes.at(-1)).toBe(80)
})

// ---- What a handler may do ----

test("a handler that unmounts an element with a report of its own waiting keeps it from being told", async (app) => {
  let told: string[] = []
  let [height, setHeight] = createSignal(10)
  let [both, setBoth] = createSignal(true)
  let errors = await errorsOf(async () => {
    await app.mount(() => (
      <view width={WIDTH}>
        <view
          height={height()}
          onResize={() => {
            told.push("first")
            if (height() !== 20) return
            setBoth(false)
            flush()
          }}
        />
        <Show when={both()}>
          <view height={height()} onResize={() => told.push("second")} />
        </Show>
      </view>
    ))
    told.length = 0
    setHeight(20)
    await app.frame()
  })
  expect(told).toEqual(["first"])
  expect(errors).toEqual([])
  await app.frame(2)
  expect(told).toEqual(["first"])
})

test("an element a handler mounts is laid out and reported in the same frame", async (app) => {
  let told: number[] = []
  let [height, setHeight] = createSignal(10)
  let [rows, setRows] = createSignal<number[]>([])
  await app.mount(() => (
    <view width={WIDTH}>
      <view height={height()} onResize={(e) => setRows(e.height === 20 ? [31, 32] : [])} />
      <For each={rows()}>
        {(row) => <view height={row} onResize={(e) => told.push(e.height)} />}
      </For>
    </view>
  ))
  setHeight(20)
  await app.frame()
  expect(told).toEqual([31, 32])
  expect(lastRounds(app).stopped).toBe(0)
})

test("a handler that reorders the elements told next leaves their reports whole", async (app) => {
  let told: string[] = []
  let [height, setHeight] = createSignal(10)
  let [order, setOrder] = createSignal(["a", "b", "c"])
  let errors = await errorsOf(async () => {
    await app.mount(() => (
      <view width={WIDTH}>
        <For each={order()}>
          {(name) => (
            <view
              height={height()}
              onResize={() => {
                told.push(name)
                if (told.length > 1) return
                setOrder(["c", "a", "b"])
                flush()
              }}
            />
          )}
        </For>
      </view>
    ))
    expect(told).toEqual(["a", "b", "c"])
    told.length = 0
    setHeight(20)
    await app.frame()
  })
  expect(told).toEqual(["a", "b", "c"])
  expect(errors).toEqual([])
})

test("a handler that throws keeps no other from its report, nor the writes from the frame", async (app) => {
  let [height, setHeight] = createSignal(10)
  let [follow, setFollow] = createSignal(0)
  let node: Node | undefined
  let errors = await errorsOf(async () => {
    await app.mount(() => (
      <view width={WIDTH}>
        <view
          height={height()}
          onResize={() => {
            throw new Error("planned")
          }}
        />
        <view height={height()} onResize={(e) => setFollow(e.height)} />
        <view ref={(n: Node) => (node = n)} height={follow()} />
      </view>
    ))
    setHeight(20)
    await app.frame()
  })
  expect(getLayoutBox(node!)!.height).toBe(20)
  expect(errors.length).toBe(2)
  expect(errors[0]).toContain("Error in onResize handler")
  expect(errors[0]).toContain("planned")
})

test("a handler taken off in the round, by another handler, is not called", async (app) => {
  let told: string[] = []
  let [height, setHeight] = createSignal(10)
  let [listening, setListening] = createSignal(true)
  await app.mount(() => (
    <view width={WIDTH}>
      <view
        height={height()}
        onResize={() => {
          told.push("first")
          if (height() !== 20) return
          setListening(false)
          flush()
        }}
      />
      <view height={height()} onResize={listening() ? () => told.push("second") : undefined} />
    </view>
  ))
  expect(told).toEqual(["first", "second"])
  setHeight(20)
  await app.frame()
  expect(told).toEqual(["first", "second", "first"])
  // Put on again, it hears the next change and not the one it missed.
  setListening(true)
  await app.frame(2)
  expect(told.length).toBe(3)
  setHeight(30)
  await app.frame()
  expect(told.slice(3)).toEqual(["first", "second"])
})

test("an onLayout handler that unsubscribes itself runs in no later round", async (app) => {
  let runs = 0
  let [height, setHeight] = createSignal(0)
  await app.mount(() => {
    let off = onLayout(() => {
      runs++
      off()
      setHeight(10)
    })
    onCleanup(off)
    return <view width={WIDTH} height={height()} />
  })
  expect(runs).toBe(1)
})

// ---- onScroll ----

test("onScroll carries the offset of the frame it runs in, and what it writes is in that frame", async (app) => {
  let scrolls: ScrollOffset[] = []
  let frames: { painted: number; told: number; follower: number }[] = []
  let [y, setY] = createSignal(0)
  let [follow, setFollow] = createSignal(0)
  let viewport: Node | undefined
  let follower: Node | undefined
  await app.mount(() => (
    <view width={WIDTH}>
      <view
        ref={(n: Node) => (viewport = n)}
        height={100}
        overflow="hidden"
        transition={{ scrollY: { duration: 200, curve: "linear" } }}
        scrollY={y()}
        onScroll={(e) => {
          scrolls.push(e)
          setFollow(e.y)
        }}
      >
        <view height={1000} flexShrink={0} />
      </view>
      <view ref={(n: Node) => (follower = n)} height={follow()} />
    </view>
  ))
  expect(scrolls).toEqual([])
  setY(400)
  while (frames.length === 0 || frames.at(-1)!.painted < 400) {
    await app.frame()
    frames.push({
      painted: getScrollOffset(viewport!)!.y,
      told: scrolls.at(-1)?.y ?? 0,
      follower: getLayoutBox(follower!)!.height,
    })
  }
  expect(frames.length).toBeGreaterThan(10)
  for (let { painted, told, follower } of frames) {
    expect(told).toBe(painted)
    // Layout rounds a box to whole device pixels.
    expect(Math.abs(follower - painted)).toBeLessThanOrEqual(1)
  }
  // Once per step, and nothing once it stands.
  let steps = new Set(frames.map((f) => f.painted).filter((at) => at > 0))
  expect(scrolls.length).toBe(steps.size)
  await app.frame(3)
  expect(scrolls.length).toBe(steps.size)
})

test("a view mounted at an offset reports it in its first frame", async (app) => {
  let scrolls: ScrollOffset[] = []
  await app.mount(() => (
    <view
      width={WIDTH}
      height={100}
      overflow="hidden"
      scrollY={40}
      onScroll={(e) => scrolls.push(e)}
    >
      <view height={1000} flexShrink={0} />
    </view>
  ))
  expect(scrolls).toEqual([{ x: 0, y: 40 }])
})
