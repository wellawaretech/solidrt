// The focus navigation brings the control it focuses into view: a Tab onto
// a row below a ScrollView's viewport scrolls the list to it, so a pad or
// remote can walk a list longer than its box. Scroll offsets and clipping
// are GPU-side tree state, so this is an app test.

import { test, expect } from "@solidrt/test"
import type { TestApp } from "@solidrt/test"
import { For, Show, createSignal, focusedNode, gamepad, onBack, onCleanup, onQuit, setFocus } from "@solidrt/core"
import type { Scroll, Virtualizer } from "@solidrt/core"
import { Button, Modal, NavShell, ScrollView, Text, TextInput, VirtualList, createFocusNav, createPress, theme } from "../src/index.ts"

// A viewport three rows tall over ten rows.
const ROW = 40
const VIEWPORT = 3 * ROW
const ROWS = Array.from({ length: 10 }, (_, i) => `Row ${i + 1}`)
// Tabs from nothing focused: the first lands on Row 1, the rest step down.
const TABS = 6

test("a Tab onto a row below the viewport scrolls it into view", async app => {
  await app.mount(() => {
    let nav = createFocusNav()
    return (
      <window {...nav.handlers}>
        <ScrollView layout={{ width: 200, height: VIEWPORT }}>
          <For each={ROWS}>{(label) => <Button layout={{ height: ROW }}>{label}</Button>}</For>
        </ScrollView>
      </window>
    )
  })
  expect(app.find({ text: `Row ${TABS}` }).visible).toBe(false)
  for (let i = 0; i < TABS; i++) await app.key("Tab")
  await app.settle()
  expect(app.find({ text: `Row ${TABS}` }).visible).toBe(true)
  expect(app.find({ text: "Row 1" }).visible).toBe(false)
})

// A `select` activation flashes the focused control's pressed state for the
// feedback duration (theme.motion.fast), as a tap would show it.
test("a select activation shows the pressed state briefly", async app => {
  let presses = 0
  let Probe = () => {
    let press = createPress({ onPress: () => presses++ })
    return (
      <view ref={press.ref} focusable {...press.handlers} width={100} height={ROW}>
        <text>{press.pressed() ? "Down" : "Up"}</text>
      </view>
    )
  }
  await app.mount(() => {
    let nav = createFocusNav()
    return (
      <window {...nav.handlers}>
        <Probe />
      </window>
    )
  })
  await app.key("Tab")
  await app.settle()
  expect(app.find({ text: "Up" }).visible).toBe(true)
  await app.key("Enter")
  expect(presses).toBe(1)
  await app.frame(1)
  expect(app.find({ text: "Down" }).visible).toBe(true)
  await app.advance(theme.motion.fast)
  await app.settle()
  expect(app.find({ text: "Up" }).visible).toBe(true)
})

// The flash's end hands the state back to a pointer press in flight: a press
// held and dragged outside shows released, not the flash's pressed.
test("a select flash during a pointer press dragged outside ends released", async app => {
  let Probe = () => {
    let press = createPress({})
    return (
      <view ref={press.ref} focusable {...press.handlers} width={100} height={ROW}>
        <text>{press.pressed() ? "Down" : "Up"}</text>
      </view>
    )
  }
  await app.mount(() => {
    let nav = createFocusNav()
    return (
      <window {...nav.handlers}>
        <Probe />
      </window>
    )
  })
  await app.key("Tab")
  await app.settle()
  await app.input([
    { type: "pointer", action: "down", x: 50, y: ROW / 2, pointerType: "touch" },
    { type: "pointer", action: "move", x: 50, y: ROW * 4, pointerType: "touch" },
  ])
  expect(app.find({ text: "Up" }).visible).toBe(true)
  await app.key("Enter")
  await app.frame(1)
  expect(app.find({ text: "Down" }).visible).toBe(true)
  await app.advance(theme.motion.fast)
  await app.frame(1)
  expect(app.find({ text: "Up" }).visible).toBe(true)
  await app.input([{ type: "pointer", action: "up", x: 50, y: ROW * 4, pointerType: "touch" }])
})

// NavShell's items are focusable: a Tab reaches one and `select` picks it,
// through the nav action registry the press registers.
test("a Tab and Enter select a NavShell item", async app => {
  let picked: unknown[] = []
  await app.mount(() => {
    let nav = createFocusNav()
    return (
      <window {...nav.handlers}>
        <NavShell items={[{ value: "home", label: "Home" }, { value: "settings", label: "Settings" }]} defaultValue="home" onChange={v => picked.push(v)}>
          <Text>Page</Text>
        </NavShell>
      </window>
    )
  })
  await app.key("Tab")
  await app.key("Tab")
  await app.key("Enter")
  await app.settle()
  expect(picked).toEqual(["settings"])
})

// ---- In a VirtualList, where the next row may not be mounted ----

const LIST_ROWS = 2000
const LIST_VIEW = 400
let mixed = (i: number) => 30 + ((i * 37) % 60)

type ListProbe = { list: Virtualizer; scroll: Scroll; mounted: Set<number> }

/** A list of rows and what is mounted of it, under a focus navigation. */
async function mountFocusList(app: TestApp, row: (item: number) => any): Promise<ListProbe> {
  let probe = { mounted: new Set() } as unknown as ListProbe
  await app.mount(() => {
    let nav = createFocusNav()
    return (
      <window {...nav.handlers}>
        <VirtualList
          each={Array.from({ length: LIST_ROWS }, (_, i) => i)}
          virtualizerRef={v => (probe.list = v)}
          scrollRef={s => (probe.scroll = s)}
          layout={{ width: 300, height: LIST_VIEW }}
        >
          {(item: number) => {
            probe.mounted.add(item)
            onCleanup(() => probe.mounted.delete(item))
            return row(item)
          }}
        </VirtualList>
      </window>
    )
  })
  await app.settle()
  return probe
}

// The controls of the rows by node, so that the focus has a name.
let controls = new Map<number, string>()
let control = (name: string, height: number) => (
  <view ref={(n: { id: number }) => void controls.set(n.id, name)} label={name} focusable height={height} width={100} />
)
let focusedName = () => controls.get(focusedNode() ?? -1)

test("a held down walks 300 rows of a VirtualList, each one in view", async app => {
  let probe = await mountFocusList(app, item => control(`row ${item}`, mixed(item)))
  await app.key("Tab")
  await app.settle()
  expect(focusedName()).toBe("row 0")
  let last = 0
  await app.input([{ type: "key", key: "ArrowDown", action: "down" }])
  for (let frames = 0; last < 300 && frames < 3000; frames++) {
    await app.frame()
    let now = Number(focusedName()?.slice(4))
    expect(now === last || now === last + 1).toBe(true)
    last = now
    expect(probe.mounted.size < 40).toBe(true)
  }
  await app.input([{ type: "key", key: "ArrowDown", action: "up" }])
  await app.settle()
  expect(last).toBe(300)
  let { y, height } = app.find({ label: focusedName()! }).box
  expect(y >= -0.5 && y + height <= LIST_VIEW + 0.5).toBe(true)
})

test("Tab goes from the last control of a row to the next row", async app => {
  let probe = await mountFocusList(app, item => (
    <view height={mixed(item)} flexDirection="row">
      {control(`row ${item} a`, 20)}
      {control(`row ${item} b`, 20)}
    </view>
  ))
  let names: string[] = []
  for (let i = 0; i < 60; i++) {
    await app.key("Tab")
    await app.settle()
    names.push(focusedName()!)
  }
  expect(names).toEqual(Array.from({ length: 60 }, (_, i) => `row ${i >> 1} ${i % 2 ? "b" : "a"}`))
  expect(probe.list.visible().start > 15).toBe(true)
  await app.key("Tab", { shift: true })
  await app.settle()
  expect(focusedName()).toBe("row 29 a")
})

test("the focused row and the rows beside it stay mounted when they scroll away", async app => {
  let probe = await mountFocusList(app, item => control(`row ${item}`, mixed(item)))
  probe.list.scrollToIndex(100, { align: "start", behavior: "instant" })
  await app.settle()
  await app.key("Tab")
  await app.settle()
  let row = Number(focusedName()!.slice(4))
  let node = focusedNode()
  for (let deltaY of [9000, -20_000]) {
    await app.input([{ type: "wheel", x: 10, y: 10, deltaX: 0, deltaY }])
    await app.settle()
    expect(focusedNode()).toBe(node)
    expect([row - 1, row, row + 1].every(item => probe.mounted.has(item))).toBe(true)
    expect(probe.mounted.has(row + 2) || probe.mounted.has(row - 2)).toBe(false)
    let { start, end } = probe.list.mounted()
    expect(end <= row - 1 || start > row + 1).toBe(true)
  }
  // The rows are where the scroller would show them.
  let { start } = probe.list.rowBox(row)
  expect(Math.abs(app.find({ label: `row ${row}` }).box.y - (start - probe.scroll.offset().y)) < 0.5).toBe(true)
  await app.key("ArrowDown")
  await app.settle()
  expect(focusedName()).toBe(`row ${row + 1}`)
  let { y, height } = app.find({ label: `row ${row + 1}` }).box
  expect(y >= -0.5 && y + height <= LIST_VIEW + 0.5).toBe(true)
  // Let go of the focus, and of the rows with it.
  probe.scroll.scrollTo({ y: 50_000, behavior: "instant" })
  await app.settle()
  setFocus(null)
  await app.settle()
  let { start: first, end: last } = probe.list.mounted()
  expect([...probe.mounted].every(item => item >= first && item < last)).toBe(true)
})

test("a focus that moves in a row far away leaves a scroll that starts with it alone", async app => {
  let probe = await mountFocusList(app, item => (
    <view height={mixed(item)}>
      {control(`left ${item}`, 10)}
      {control(`right ${item}`, 10)}
    </view>
  ))
  let nodeOf = (name: string) => [...controls].findLast(([, of]) => of === name)![0]
  probe.list.scrollToIndex(1000, { align: "start", behavior: "instant" })
  await app.settle()
  setFocus(nodeOf("left 1001"))
  await app.settle()
  probe.list.scrollToIndex(300, { align: "start", behavior: "instant" })
  await app.settle()
  let { y } = app.find({ label: "left 300" }).box
  setFocus(nodeOf("right 1001"))
  probe.scroll.scrollBy({ y: 200 })
  await app.settle()
  expect(focusedName()).toBe("right 1001")
  expect(Math.abs(app.find({ label: "left 300" }).box.y - (y - 200)) < 0.1).toBe(true)
  setFocus(null)
})

test("the focused row stays mounted also when another row has its key", async app => {
  let list!: Virtualizer
  // Row 20 is row 10 again.
  let items = Array.from({ length: LIST_ROWS }, (_, i) => (i === 20 ? 10 : i))
  await app.mount(() => (
    <VirtualList each={items} virtualizerRef={v => (list = v)} overscan={2000} layout={{ width: 300, height: LIST_VIEW }}>
      {(item: number, index: () => number) => control(`row ${index()}`, 40)}
    </VirtualList>
  ))
  await app.settle()
  let node = [...controls].findLast(([, name]) => name === "row 20")![0]
  setFocus(node)
  await app.settle()
  list.scrollToIndex(1000, { behavior: "instant" })
  await app.settle()
  expect(focusedNode()).toBe(node)
  expect(focusedName()).toBe("row 20")
  setFocus(null)
})

test("Tab to the next control of a row that scrolled far away shows it", async app => {
  let probe = await mountFocusList(app, item => (
    <view height={mixed(item)} flexDirection="row">
      {control(`row ${item} a`, 20)}
      {control(`row ${item} b`, 20)}
    </view>
  ))
  await app.key("Tab")
  await app.settle()
  let row = 0
  for (let away of [300, 900, 1500]) {
    probe.list.scrollToIndex(away, { behavior: "instant" })
    await app.settle()
    await app.key("Tab")
    await app.settle()
    expect(focusedName()).toBe(`row ${row} b`)
    let { y, height } = app.find({ label: `row ${row} b` }).box
    expect({ away, inView: y >= -0.5 && y + height <= LIST_VIEW + 0.5 }).toEqual({ away, inView: true })
    await app.key("Tab")
    await app.settle()
    row++
    expect(focusedName()).toBe(`row ${row} a`)
  }
})

test("a wheel that brings the focused row back moves the rows by the wheel, whatever is between", async app => {
  let probe = await mountFocusList(app, item => control(`row ${item}`, mixed(item)))
  probe.list.scrollToIndex(500, { align: "start", behavior: "instant" })
  await app.settle()
  await app.key("Tab")
  await app.settle()
  probe.list.scrollToIndex(560, { align: "start", behavior: "instant" })
  await app.settle()
  let focused = Number(focusedName()!.slice(4))
  let deltaY = Math.round(probe.list.rowBox(focused).start - probe.scroll.offset().y - 100)
  let places = () => new Map([...probe.mounted].map(item => [item, app.find({ label: `row ${item}` }).box.y]))
  let moved = 0
  let before = places()
  await app.input([{ type: "wheel", x: 10, y: 10, deltaX: 0, deltaY }])
  for (let frame = 0; frame < 120; frame++) {
    let now = places()
    let shared = [...now.keys()].find(item => before.has(item) && now.get(item)! > 0 && now.get(item)! < LIST_VIEW)!
    moved += now.get(shared)! - before.get(shared)!
    before = now
    await app.frame()
  }
  expect(Math.abs(moved + deltaY) < 1).toBe(true)
})

test("a TextInput in a row keeps its text and the focus while it is scrolled away", async app => {
  let probe = await mountFocusList(app, item => (
    <view height={50} label={`row ${item}`}>
      <TextInput />
    </view>
  ))
  await app.tap(app.find({ label: "row 3" }))
  await app.type("hello")
  await app.settle()
  let node = focusedNode()
  expect(node !== null).toBe(true)
  let text = () => app.find({ label: "row 3" }).findAll({ text: /hello/ }).map(found => found.text)
  expect(text()).toEqual(["hello"])
  await app.input([{ type: "wheel", x: 10, y: 10, deltaX: 0, deltaY: 20_000 }])
  await app.settle()
  expect(focusedNode()).toBe(node)
  await app.type(" there")
  await app.settle()
  await app.input([{ type: "wheel", x: 10, y: 10, deltaX: 0, deltaY: -20_000 }])
  await app.settle()
  expect(focusedNode()).toBe(node)
  expect(text()).toEqual(["hello there"])
  expect(probe.scroll.offset().y).toBe(0)
})

test("a focused cell of a list in a row of a list keeps both its cell and its row", async app => {
  let probe = await mountFocusList(app, item => (
    <VirtualList each={Array.from({ length: 200 }, (_, i) => i)} horizontal layout={{ height: 60 }}>
      {(cell: number) => control(`cell ${item}/${cell}`, 60)}
    </VirtualList>
  ))
  await app.key("Tab")
  await app.settle()
  let node = focusedNode()
  expect(focusedName()).toBe("cell 0/0")
  await app.input([{ type: "wheel", x: 10, y: 10, deltaX: 5000, deltaY: 0 }])
  await app.settle()
  await app.input([{ type: "wheel", x: 10, y: 10, deltaX: 0, deltaY: 5000 }])
  await app.settle()
  expect(probe.list.visible().start > 50).toBe(true)
  expect(focusedNode()).toBe(node)
  expect(app.find({ label: "cell 0/0" }).exists).toBe(true)
  await app.key("ArrowRight")
  await app.settle()
  expect(focusedName()).toBe("cell 0/1")
  expect(app.find({ label: "cell 0/1" }).visible).not.toBe(false)
})

/** A press of one button of a synthetic pad. */
let padPress = (app: TestApp, button: string) =>
  app.input([{ type: "gamepad", action: "set", slot: 0, buttons: [button], holdMs: 100 }])

test("the pad's east button closes what is open, one step a press, and never leaves the app", async (app) => {
  let steps: string[] = []
  let offBack = onBack((e) => {
    steps.push("screen")
    if (steps.filter((step) => step === "screen").length === 1) e.preventDefault()
  })
  // An exit runs these first.
  let quits = 0
  let offQuit = onQuit(() => {
    quits++
  })
  let [open, setOpen] = createSignal(false)
  try {
    await app.mount(() => {
      let nav = createFocusNav()
      return (
        <window {...nav.handlers}>
          <Text>under</Text>
          <Show when={open()}>
            <Modal
              onClose={() => {
                steps.push("modal")
                setOpen(false)
              }}
            >
              <Button>Fine</Button>
            </Modal>
          </Show>
        </window>
      )
    })
    await app.input([{ type: "gamepad", action: "connect" }])
    setOpen(true)
    await app.settle()
    await padPress(app, "east")
    await app.settle()
    expect(steps).toEqual(["modal"])
    expect(app.find({ text: "Fine" }).visible).toBe(false)
    await padPress(app, "east")
    expect(steps).toEqual(["modal", "screen"])
    // Nothing takes this one: the app stays.
    await padPress(app, "east")
    await app.settle()
    expect(steps).toEqual(["modal", "screen", "screen"])
    expect(quits).toBe(0)
    // An Escape is one back, not one more through the nav.
    await app.key("Escape")
    expect(steps).toEqual(["modal", "screen", "screen", "screen"])
  } finally {
    offBack()
    offQuit()
  }
})

test("an app takes the east button off cancel", async (app) => {
  let backs = 0
  let presses = 0
  let offBack = onBack((e) => {
    backs++
    e.preventDefault()
  })
  try {
    await app.mount(() => {
      let nav = createFocusNav()
      nav.input.disable("cancel")
      nav.input.bind("select", gamepad().button("east"))
      return (
        <window {...nav.handlers}>
          <Button onPress={() => presses++}>Go</Button>
        </window>
      )
    })
    await app.input([{ type: "gamepad", action: "connect" }])
    await app.key("Tab")
    await padPress(app, "east")
    expect([presses, backs]).toEqual([1, 0])
  } finally {
    offBack()
  }
})
