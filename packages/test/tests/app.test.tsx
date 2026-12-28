// The app layer of the test harness, tested with itself: mounting, naming
// nodes (text, label, ref), reading them, and input through the real
// pipeline. What is under test here is @solidrt/test and the runtime
// verbs beneath it, on plain host elements.

import { test, expect } from "../src/index.ts"
import { createSignal, displayScale, onResize, setFocus, windowSize } from "@solidrt/core"
import { openFiles } from "flux:dialog"
import { setWindow } from "sol:test"

function Counter() {
  let [count, setCount] = createSignal(0)
  return (
    <view flexDirection="column" gap={10} padding={20}>
      <text fontSize={20}>{String(count())}</text>
      <view label="increment" width={120} height={40} onPointerDown={() => setCount(count() + 1)}>
        <text>Increment</text>
      </view>
    </view>
  )
}

test("mount puts content in a window and returns its locator", async app => {
  let root = await app.mount(() => <Counter />)
  expect(root.record.kind).toBe("window")
  expect(app.time).toBe(0)
  expect(root.find({ text: "Increment" }).visible).toBe(true)
  expect(app.find({ label: "increment" }).box.width).toBe(120)
})

function Contradiction(): null {
  throw new Error("Contradiction: these props contradict")
}

test("mountFails resolves to the error the error window shows", async app => {
  let error = await app.mountFails(() => <Contradiction />)
  expect(error.message).toBe("Contradiction: these props contradict")
  expect(app.find({ text: "Contradiction: these props contradict" }).visible).toBe(true)
})

test("mountFails rejects when the app mounts without an error", async app => {
  let message = ""
  await app.mountFails(() => <Counter />).catch((err: Error) => (message = err.message))
  expect(message).toContain("mounted without an error")
})

test("a tap goes through the hit test and the tree is current after it", async app => {
  let counter = await app.mount(() => <Counter />)
  expect(counter.find({ text: "0" }).exists).toBe(true)
  await app.tap(counter.find({ text: "Increment" }))
  expect(counter.find({ text: "1" }).exists).toBe(true)
  await app.tap(app.find({ label: "increment" }), { pointerType: "touch" })
  expect(counter.find({ text: "2" }).visible).toBe(true)
})

test("a ref is a locator, and layout reads through it", async app => {
  let main = app.ref()
  await app.mount(() => (
    <view flexDirection="row" width={300} height={50}>
      <view width={100} />
      <view ref={main} flexGrow={1} />
    </view>
  ))
  expect(main.box.width).toBe(200)
  expect(main.box.x).toBe(100)
})

test("find is exact, a pattern matches a part, and a locator is strict", async app => {
  await app.mount(() => (
    <view flexDirection="column">
      <text>Save</text>
      <text>Save as</text>
      <text label="status">Saved 3 files</text>
    </view>
  ))
  expect(app.find({ text: "Save" }).text).toBe("Save")
  expect(app.findAll({ text: /^Save/ }).length).toBe(3)
  expect(app.find({ text: /\d+ files/ }).record.label).toBe("status")
  expect(app.find({ label: "status", kind: "text" }).exists).toBe(true)
  expect(app.find({ text: "save" }).exists).toBe(false)
  expect(() => app.find({ text: /^Save/ }).text).toThrow("3 nodes match")
  expect(() => app.find({ text: "Open" }).text).toThrow('texts there: "Save", "Save as", "Saved 3 files"')
  expect(() => app.find({ name: "x" } as never)).toThrow('unknown query field "name"')
})

test("visible is painted: clipped away, faded out and unmounted are not", async app => {
  let [shown, setShown] = createSignal(true)
  await app.mount(() => (
    <view flexDirection="column" width={200} height={100} overflow="hidden">
      <text>inside</text>
      <view height={200} flexShrink={0} />
      <text>below the fold</text>
      <view opacity={0}>
        <text>faded</text>
      </view>
      {shown() && <text>conditional</text>}
    </view>
  ))
  expect(app.find({ text: "inside" }).visible).toBe(true)
  expect(app.find({ text: "below the fold" }).exists).toBe(true)
  expect(app.find({ text: "below the fold" }).visible).toBe(false)
  expect(app.find({ text: "faded" }).visible).toBe(false)
  setShown(false)
  await app.frame()
  expect(app.find({ text: "conditional" }).exists).toBe(false)
  expect(app.find({ text: "conditional" }).visible).toBe(false)
})

test("a tap on a covered node fails and names the cover", async app => {
  let taps = 0
  await app.mount(() => (
    <view width={300} height={200}>
      <view label="button" width={100} height={40} onPointerDown={() => taps++}>
        <text>Buy</text>
      </view>
      <view label="scrim" position="absolute" x={0} y={0} width={300} height={200} pointerEvents="all" />
    </view>
  ))
  let failure = ""
  try {
    await app.tap(app.find({ label: "button" }))
  } catch (e) {
    failure = (e as Error).message
  }
  expect(failure).toContain('is covered at its center (50, 20) by view labelled "scrim"')
  expect(taps).toBe(0)
  // A point lands on whatever is there.
  await app.tap({ x: 50, y: 20 })
  expect(taps).toBe(0)
})

// The message a gesture fails with, or "" when it lands.
async function failureOf(gesture: () => Promise<void>): Promise<string> {
  try {
    await gesture()
  } catch (e) {
    return (e as Error).message
  }
  return ""
}

test("a tap on a node wider than its scroller lands on its visible part", async app => {
  let [scroll, setScroll] = createSignal(0)
  let downs: number[] = []
  await app.mount(() => (
    <view width={200} height={100} overflow="hidden" scrollX={scroll()}>
      <view label="wide" width={5000} height={40} flexShrink={0} onPointerDown={e => downs.push(e.clientX)} />
    </view>
  ))
  let wide = app.find({ label: "wide" })
  await app.tap(wide)
  // The scroller cuts the node's right side: the center of what is left.
  expect(downs).toEqual([100])
  // Scrolled to the node's right end, its left side is cut instead.
  setScroll(4900)
  await app.frame()
  await app.tap(wide)
  expect(downs).toEqual([100, 50])
  expect(wide.record.visible).toEqual({ x: 0, y: 0, width: 100, height: 40 })
})

test("a tap on a node past the window's edge lands on the part inside it", async app => {
  let downs: number[] = []
  await app.mount(() => (
    <view flexDirection="row">
      <view width={350} height={40} flexShrink={0} />
      <view label="edge" width={100} height={40} flexShrink={0} onPointerDown={e => downs.push(e.clientX)} />
    </view>
  ))
  await app.tap(app.find({ label: "edge" }))
  expect(downs).toEqual([375])
}, { size: [400, 300] })

test("a drag between cut nodes runs between their visible parts", async app => {
  let seen: string[] = []
  await app.mount(() => (
    <view
      width={200}
      height={100}
      overflow="hidden"
      onPointerDown={e => seen.push(`down ${e.clientX},${e.clientY}`)}
      onPointerUp={e => seen.push(`up ${e.clientX},${e.clientY}`)}
    >
      <view label="from" width={5000} height={40} flexShrink={0} />
      <view label="to" width={5000} height={100} flexShrink={0} />
    </view>
  ))
  await app.drag(app.find({ label: "from" }), app.find({ label: "to" }))
  // "to" hangs out below the scroller too: 40 to 100 of it is in view.
  expect(seen).toEqual(["down 100,20", "up 100,70"])
})

test("a gesture on a node with no visible part says why", async app => {
  await app.mount(() => (
    <view flexDirection="column">
      <view label="list" width={200} height={100} overflow="hidden" flexDirection="column">
        <view height={200} flexShrink={0} />
        <view label="below the fold" width={50} height={20} flexShrink={0} />
      </view>
      <view label="veil" opacity={0}>
        <view label="under the veil" width={50} height={20} />
      </view>
      <view label="faded" width={50} height={20} opacity={0} />
      <view label="no area" width={0} height={0} />
      <view label="shut" display="none">
        <view label="in the shut view" width={50} height={20} />
      </view>
      <view label="gone" width={50} height={20} display="none" />
      <view height={1000} flexShrink={0} />
      <view label="off screen" width={50} height={20} flexShrink={0} />
    </view>
  ))
  let reasons = [
    ["below the fold", 'view labelled "list" clips it away'],
    ["under the veil", 'view labelled "veil" is faded out'],
    ["faded", "it is faded out"],
    ["no area", "its painted box has no area"],
    ["in the shut view", 'view labelled "shut" is not displayed'],
    ["gone", "it is not displayed"],
    ["off screen", "it is outside the window"],
  ]
  for (let [label, reason] of reasons) {
    let node = app.find({ label: label! })
    let what = `view labelled ${JSON.stringify(label)} is not visible: ${reason} (its painted box is`
    expect(await failureOf(() => app.tap(node))).toContain(`tap: ${what}`)
    expect(await failureOf(() => app.drag({ x: 1, y: 1 }, node))).toContain(`drag: ${what}`)
    expect(node.record.visible).toBe(false)
  }
})

// A rotation is cut along its own edges, and aimed at the centroid of what
// is left: the center of the cut part's bounds can lie off the node, on
// the page under it.
test("a tap on a rotated node cut by the window lands on the node", async app => {
  let downs: string[] = []
  await app.mount(() => (
    <view label="page" width={320} height={300} onPointerDown={() => downs.push("page")}>
      <view
        label="bar"
        position="absolute"
        left={100}
        top={145}
        width={400}
        height={10}
        rotate={Math.PI / 4}
        onPointerDown={() => downs.push("bar")}
      />
    </view>
  ))
  await app.tap(app.find({ label: "bar" }))
  expect(downs).toEqual(["bar", "page"])
}, { size: [320, 300] })

test("a tap on a node cut by a rotated clipper lands on the node", async app => {
  let downs: string[] = []
  await app.mount(() => (
    <view label="page" width={400} height={400} onPointerDown={() => downs.push("page")}>
      <view label="card" width={200} height={200} overflow="hidden" rotate={Math.PI / 4}>
        <view label="long" width={2000} height={30} flexShrink={0} onPointerDown={() => downs.push("long")} />
      </view>
    </view>
  ))
  await app.tap(app.find({ label: "long" }))
  expect(downs).toEqual(["long", "page"])
})

// The container a node sits in reaches it only when the node takes no
// pointer events itself.
test("a tap on a node that lets pointers through lands on its container", async app => {
  let downs: string[] = []
  await app.mount(() => (
    <view label="pad" width={200} height={100} onPointerDown={() => downs.push("pad")}>
      <view label="ghost" width={100} height={40} pointerEvents="none" />
    </view>
  ))
  await app.tap(app.find({ label: "ghost" }))
  expect(downs).toEqual(["pad"])
})

// A clipper with no extent across the axis it clips still clips only that
// axis: a zero-height anchor with overflowX hidden shows a child hanging
// below it.
test("a tap on a node under a zero-height clipper lands on it", async app => {
  let downs: string[] = []
  await app.mount(() => (
    <view label="anchor" width={200} height={0} overflowX="hidden">
      <view
        label="menu"
        position="absolute"
        left={20}
        top={10}
        width={100}
        height={50}
        onPointerDown={() => downs.push("menu")}
      />
    </view>
  ))
  let menu = app.find({ label: "menu" })
  expect(menu.visible).toBe(true)
  expect(menu.record.visible).toBeUndefined()
  await app.tap(menu)
  expect(downs).toEqual(["menu"])
})

// A rotated clipper that snips the corners off a square upright in the
// window keeps the square's bounds; the record still says it was cut.
test("a cut that keeps the bounds is still recorded as a cut", async app => {
  await app.mount(() => (
    <view width={200} height={200}>
      <view position="absolute" left={50} top={50} width={100} height={100} overflow="hidden" rotate={Math.PI / 4}>
        <view label="square" position="absolute" left={5} top={5} width={90} height={90} rotate={-Math.PI / 4} />
      </view>
    </view>
  ))
  let square = app.find({ label: "square" })
  expect(square.record.visible).toEqual(square.box)
})

// The aim is not rounded off a sliver: a node that shows a few thousandths
// of a point at its clipper's edge is still tapped inside that sliver.
test("a tap on a sliver at a clipper's edge lands on it", async app => {
  let downs: string[] = []
  await app.mount(() => (
    <view width={200} height={100} overflow="hidden">
      <view
        label="sliver"
        position="absolute"
        left={199.996}
        top={0}
        width={50}
        height={40}
        onPointerDown={() => downs.push("sliver")}
      />
    </view>
  ))
  await app.tap(app.find({ label: "sliver" }))
  expect(downs).toEqual(["sliver"])
})

// A container that captures every pointer in its box takes the tap on what
// it holds: the tap on the label reaches the button.
test("a tap on a node in a capturing container lands on the container", async app => {
  let downs: string[] = []
  await app.mount(() => (
    <view label="button" pointerEvents="all" onPointerDown={() => downs.push("button")}>
      <text>Save</text>
    </view>
  ))
  await app.tap(app.find({ text: "Save" }))
  expect(downs).toEqual(["button"])
})

// A span is hit by its glyphs, so it is aimed at them: the center of the
// text's frame is on other words.
test("a tap on a span lands in its own glyphs", async app => {
  let downs: string[] = []
  await app.mount(() => (
    <text width={600}>
      <span onPointerDown={() => downs.push("first")}>the first words of the line, </span>
      <span onPointerDown={() => downs.push("last")}>last</span>
    </text>
  ))
  await app.tap(app.find({ text: "last" }))
  expect(downs).toEqual(["last"])
})

// A text takes the pointer only inside the frame it is hit in (a d-text:
// its parent's), so a label whose glyphs run out of its cell is tapped in
// the glyphs inside the cell.
test("a tap on a label running out of its cell lands in its frame", async app => {
  let downs: string[] = []
  await app.mount(() => (
    <view flexDirection="column">
      <view flexDirection="row">
        <view width={200} height={30} />
        <view width={100} height={30}>
          <d-text anchorX="end" x={100}>
            <span onPointerDown={() => downs.push("end")}>a long label text here that runs out</span>
          </d-text>
        </view>
      </view>
      <view width={100} height={40}>
        <d-text anchorX="start" x={85} fontSize={30}>
          <span onPointerDown={() => downs.push("wide")}>wide</span>
        </d-text>
      </view>
      <view width={60} height={30} overflow="hidden" scrollX={30}>
        <d-text anchorX="start">
          <span onPointerDown={() => downs.push("scrolled")}>alphabetical </span>
          <span>order</span>
        </d-text>
      </view>
      <view width={100} height={40}>
        <d-text anchorX="start" x={60} onPointerDown={() => downs.push("plain")}>
          a label wider than its cell
        </d-text>
      </view>
    </view>
  ))
  // A span with a handler holds its string as a span of its own: the
  // string's span is the one named, and its tap bubbles to the handler.
  await app.tap(app.find({ kind: "span", text: "a long label text here that runs out" }))
  await app.tap(app.find({ kind: "span", text: "wide" }))
  await app.tap(app.find({ kind: "span", text: "alphabetical " }))
  await app.tap(app.find({ text: "a label wider than its cell" }))
  expect(downs).toEqual(["end", "wide", "scrolled", "plain"])
})

// A span's box is its text's frame, so its record carries the aim even
// where nothing cuts it: the box's center is on other words.
test("an uncut span's record carries its aim", async app => {
  let downs: string[] = []
  await app.mount(() => (
    <text width={120}>
      <span onPointerDown={() => downs.push("first")}>first words that wrap over lines </span>
      <span onPointerDown={() => downs.push("tail")}>tail</span>
    </text>
  ))
  let tail = app.find({ kind: "span", text: "tail" })
  let record = tail.record
  expect(record.visible).toBeUndefined()
  expect(record.aim).toBeDefined()
  await app.tap({ x: record.x + record.width / 2, y: record.y + record.height / 2 }, { pointerType: "touch" })
  expect(downs).toEqual(["first"])
  await app.tap(tail, { pointerType: "touch" })
  expect(downs).toEqual(["first", "tail"])
})

// A line takes the pointer near its stroke only, not anywhere in the frame
// it is drawn in; a tap on the line is aimed on its stroke.
test("a line is tapped on its stroke, not anywhere in its frame", async app => {
  let downs: string[] = []
  await app.mount(() => (
    <view width={200} height={100} onPointerDown={() => downs.push("view")}>
      <d-line label="rule" x1={0} y1={5} x2={40} y2={5} onPointerDown={() => downs.push("line")} />
    </view>
  ))
  await app.tap({ x: 20, y: 51 })
  expect(downs).toEqual(["view"])
  await app.tap(app.find({ label: "rule" }))
  expect(downs).toEqual(["view", "line", "view"])
})

// A thin line's pointer reach runs past its paint. Here the stroke is painted
// above the clipper and only the reach comes into it, under a wrapper whose
// box holds neither: the tap is aimed into the reach and lands on the line.
test("a tap on a thin line whose reach alone is inside its clipper lands on it", async app => {
  let downs: string[] = []
  await app.mount(() => (
    <view width={400} height={300}>
      <view
        label="clipper"
        position="absolute"
        left={100}
        top={100}
        width={200}
        height={100}
        overflow="hidden"
        onPointerDown={() => downs.push("clipper")}
      >
        <view position="absolute" left={0} top={-50} width={200} height={40}>
          <d-line
            label="rule"
            x1={0}
            y1={48.5}
            x2={150}
            y2={48.5}
            strokeWidth={1}
            color="#ff0000"
            onPointerDown={() => downs.push("line")}
          />
        </view>
      </view>
    </view>
  ))
  await app.frame(2)
  await app.tap(app.find({ label: "rule" }))
  expect(downs).toEqual(["line", "clipper"])
})

// Under a perspective the hit test inverts the plane's projection, so a
// child of a card turned in depth is taken where it is painted.
test("a tap on a child of a card in perspective lands on it", async app => {
  let downs: string[] = []
  await app.mount(() => (
    <view width={400} height={300}>
      <view width={200} height={150} perspective={400} rotateY={1}>
        <view
          label="child"
          position="absolute"
          left={20}
          top={20}
          width={60}
          height={40}
          onPointerDown={() => downs.push("child")}
        />
      </view>
    </view>
  ))
  await app.tap(app.find({ label: "child" }))
  expect(downs).toEqual(["child"])
})

// A card in perspective whose far side reaches behind the eye is seen and
// tapped by its part in front.
test("a card reaching behind the eye is visible and tapped", async app => {
  let downs: string[] = []
  await app.mount(() => (
    <view
      label="card"
      position="absolute"
      left={100}
      top={100}
      width={600}
      height={200}
      perspective={150}
      rotateY={1}
      onPointerDown={() => downs.push("card")}
    >
      <d-rect color="#00ff00" />
    </view>
  ))
  let card = app.find({ label: "card" })
  expect(card.visible).toBe(true)
  expect(card.record.visible).not.toBe(false)
  await app.tap(card)
  expect(downs).toEqual(["card"])
})

// A design-size view takes the pointer only inside the design rect its fit
// letterboxes in its box, so a tap on it is aimed there.
test("a tap on a design-size view lands in its design area", async app => {
  let downs: string[] = []
  await app.mount(() => (
    <view width={220} height={100} overflow="hidden" onPointerDown={() => downs.push("clipper")}>
      <view label="stage" width={400} height={100} designSize={[100, 100]} onPointerDown={() => downs.push("stage")} />
    </view>
  ))
  await app.tap(app.find({ label: "stage" }))
  expect(downs).toEqual(["stage", "clipper"])
})

// A label drawn beside a marker, outside the frame it is hit in: a user
// sees it, so it is visible, and a tap on it says why it cannot land.
test("a label painted out of its frame is visible and takes no tap", async app => {
  await app.mount(() => (
    <view width={200} height={100}>
      <view position="absolute" left={50} top={50} width={0} height={0}>
        <d-text>Pinned</d-text>
      </view>
      <view position="absolute" left={0} top={0} width={10} height={10} overflow="hidden">
        <d-text x={14} anchorX="start">
          Cropped
        </d-text>
      </view>
    </view>
  ))
  let label = app.find({ text: "Pinned" })
  expect(label.visible).toBe(true)
  expect(label.record.visible).toBeUndefined()
  expect(label.record.aim).toBe(null)
  expect(await failureOf(() => app.tap(label))).toContain(
    'tap: text "Pinned" takes no pointer: its glyphs lie outside the frame it takes a pointer in',
  )
  // The same label in a cell that clips is painted nowhere.
  expect(app.find({ text: "Cropped" }).visible).toBe(false)
})

// A span that a maxLines cut off has no glyph laid out: nothing of it is
// seen, and a tap on it says so.
test("a span cut off by maxLines is not visible", async app => {
  await app.mount(() => (
    <text width={80} maxLines={1}>
      <span>first words here </span>
      <span>second</span>
    </text>
  ))
  let second = app.find({ text: "second" })
  expect(second.visible).toBe(false)
  expect(await failureOf(() => app.tap(second))).toContain(
    'tap: span "second" is not visible: none of its glyphs is laid out',
  )
})

// A node whose hit shape is not its box is missed at its center: the tap
// throws rather than land on the container under it.
test("a tap on a path whose center is off its shape throws", async app => {
  let downs: string[] = []
  await app.mount(() => (
    <view label="pad" width={200} height={200} onPointerDown={() => downs.push("pad")}>
      <d-path label="corner" d="M0 0 L100 0 L100 10 L10 10 L10 100 L0 100 Z" color="#ffffff" />
    </view>
  ))
  let failure = await failureOf(() => app.tap(app.find({ label: "corner" })))
  expect(failure).toContain(
    'tap: path labelled "corner" does not take the pointer at its center (50, 50); view labelled "pad", which holds it, takes it there',
  )
  expect(downs).toEqual([])
})

test("a drag moves once per frame and lifts at the end point", async app => {
  let seen: string[] = []
  await app.mount(() => (
    <view
      label="pad"
      width={300}
      height={100}
      onPointerDown={e => seen.push(`down ${e.clientX}`)}
      onPointerMove={e => seen.push(`move ${e.clientX}`)}
      onPointerUp={e => seen.push(`up ${e.clientX}`)}
    />
  ))
  let start = app.time
  await app.drag({ x: 10, y: 50 }, { x: 70, y: 50 }, { durationMs: 50, pointerType: "touch" })
  expect(seen).toEqual(["down 10", "move 30", "move 50", "move 70", "up 70"])
  // Three moves, the up and the closing frame.
  expect(Math.round((app.time - start) * 60 / 1000)).toBe(5)
})

test("a mouse tap hovers before it presses, a touch tap does not", async app => {
  let seen: string[] = []
  await app.mount(() => (
    <view
      width={100}
      height={100}
      onPointerEnter={() => seen.push("enter")}
      onPointerDown={() => seen.push("down")}
      onPointerUp={() => seen.push("up")}
    />
  ))
  await app.tap({ x: 50, y: 50 })
  expect(seen).toEqual(["enter", "down", "up"])
})

test("a tap is never 0 ms: its up is a frame after its down, or holdMs", async app => {
  let stamps: number[] = []
  await app.mount(() => <view width={100} height={100} onPointerDown={e => stamps.push(e.timeStamp)} onPointerUp={e => stamps.push(e.timeStamp)} />)
  await app.tap({ x: 50, y: 50 }, { pointerType: "touch" })
  await app.tap({ x: 50, y: 50 }, { pointerType: "touch", holdMs: 100 })
  expect(stamps.length).toBe(4)
  expect(stamps[1]! - stamps[0]!).toBe(1)
  expect(stamps[3]! - stamps[2]!).toBe(100)
}, { fps: 1000 })

// A layout that switches at a breakpoint: what a sized test is for.
const NARROW_BELOW = 600
function Shell() {
  return <text>{windowSize().width < NARROW_BELOW ? "narrow" : "wide"}</text>
}

test("a sized test mounts at that size and scale, and the pixels follow the scale", async app => {
  let root = await app.mount(() => <Shell />)
  expect(root.box).toMatchObject({ x: 0, y: 0, width: 390, height: 844 })
  expect(windowSize()).toEqual({ width: 390, height: 844 })
  expect(displayScale()).toBe(3)
  expect(root.find({ text: "narrow" }).visible).toBe(true)
  let image = root.pixels()
  expect(image.width).toBe(1170)
  expect(image.height).toBe(2532)
}, { size: [390, 844], scale: 3 })

test("the test after a sized one is back at the run's window", async app => {
  let root = await app.mount(() => <Shell />)
  expect(root.box).toMatchObject({ width: 1280, height: 720 })
  expect(displayScale()).toBe(1)
  expect(root.find({ text: "wide" }).visible).toBe(true)
  expect(root.pixels().width).toBe(1280)
})

test("a scale alone keeps the run's size", async app => {
  let root = await app.mount(() => <Shell />)
  expect(root.box).toMatchObject({ width: 1280, height: 720 })
  expect(displayScale()).toBe(2)
  expect(root.pixels().width).toBe(2560)
}, { scale: 2 })

test("a size alone keeps scale 1", async app => {
  let root = await app.mount(() => <Shell />)
  expect(root.box).toMatchObject({ width: 500, height: 400 })
  expect(displayScale()).toBe(1)
  expect(root.find({ text: "narrow" }).visible).toBe(true)
  expect(root.pixels()).toMatchObject({ width: 500, height: 400 })
}, { size: [500, 400] })

test("a test has the run's window from its first line, ahead of the mount", () => {
  expect(windowSize()).toEqual({ width: 1280, height: 720 })
  expect(displayScale()).toBe(1)
})

test("a sized test has its own window there", () => {
  expect(windowSize()).toEqual({ width: 500, height: 400 })
  expect(displayScale()).toBe(2)
}, { size: [500, 400], scale: 2 })

test("a size that is the run's own is no resize for the app", async app => {
  let widths: number[] = []
  onResize(size => widths.push(size.width))
  await app.mount(() => <Shell />)
  await app.frame()
  expect(widths).toEqual([1280])
}, { size: [1280, 720] })

test("the window is set before the first frame, in whole pixels", async app => {
  expect(() => setWindow(101, 100, 1.5)).toThrow("not a whole number of pixels")
  expect(() => setWindow(0, 100, null)).toThrow("positive integer")
  expect(() => setWindow(null, null, -1)).toThrow("positive number")
  await app.mount(() => <Shell />)
  await app.frame()
  expect(() => setWindow(400, 300, null)).toThrow("before the first frame")
})

test("a key and typed text reach the focused node", async app => {
  let seen: string[] = []
  let field: { id: number } | undefined
  await app.mount(() => (
    <view
      ref={(node: { id: number }) => (field = node)}
      width={100}
      height={30}
      onKeyDown={e => seen.push(`down ${e.key}`)}
      onKeyUp={e => seen.push(`up ${e.key}`)}
      onTextInput={e => seen.push(`text ${e.text}`)}
    />
  ))
  setFocus(field!.id)
  await app.key("Enter")
  await app.type("hi")
  expect(seen).toEqual(["down Enter", "up Enter", "text hi"])
})

test("load starts an entry the way the runtime does", async app => {
  let root = await app.load(() => import("./fixtures/entry.tsx"))
  expect(root.record.kind).toBe("window")
  expect(root.find({ text: "from the entry" }).visible).toBe(true)
  let failure = ""
  try {
    await app.mount(() => <view />)
  } catch (e) {
    failure = (e as Error).message
  }
  expect(failure).toContain("a test is one app")
})

test("a cancel is the pointer's end: onPointerCancel, no up, and the press under it fires nothing", async app => {
  let seen: string[] = []
  await app.mount(() => (
    <view
      width={200}
      height={200}
      onPointerDown={() => seen.push("down")}
      onPointerUp={() => seen.push("up")}
      onPointerCancel={e => seen.push(`cancel ${e.clientX},${e.clientY} ${e.pointerType}`)}
      onPointerLeave={() => seen.push("leave")}
    />
  ))
  await app.input([
    { type: "pointer", action: "down", x: 5, y: 5, pointerType: "touch" },
    { type: "pointer", action: "move", x: 50, y: 50, pointerType: "touch", delayMs: 20 },
    { type: "pointer", action: "cancel", x: 60, y: 60, pointerType: "touch", delayMs: 20 },
  ])
  expect(seen).toEqual(["down", "cancel 60,60 touch", "leave"])
})

test("raw events in the control API's shape, with app time between them", async app => {
  let seen: string[] = []
  await app.mount(() => (
    <view width={200} height={200} onPointerDown={e => seen.push(`down ${e.timeStamp}`)} onPointerUp={e => seen.push(`up ${e.timeStamp}`)} />
  ))
  await app.input([
    { type: "pointer", action: "down", x: 5, y: 5, pointerType: "touch", delayMs: 20 },
    { type: "pointer", action: "up", x: 5, y: 5, pointerType: "touch", delayMs: 250 },
  ])
  expect(seen).toEqual(["down 20", "up 270"])
  let failure = ""
  try {
    await app.input([{ type: "pointer", action: "press", x: 1, y: 1 }])
  } catch (e) {
    failure = (e as Error).message
  }
  expect(failure).toContain("pointer action must be down, up, cancel, move, tap or drag")
}, { fps: 1000 })

test("the dialog reads as available: the test answers the dialogs", async app => {
  expect(Flux.availability("dialog")).toBe("available")
  let asked = app.dialog({ cancel: true })
  expect(await openFiles()).toEqual([])
  expect((await asked).kind).toBe("openFiles")
})
