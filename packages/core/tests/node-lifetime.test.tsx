// Node lifetime follows the reactive scope that built it, not the tick
// (okf/done/renderer-node-lifetime.md): a node lives while it is mounted or
// while its owner lives. Removed in one tick and inserted again in a later
// one, it is still there: a nested <Errored> reset, a <Loading on> re-arm,
// a children()-resolved slot under a remounting wrapper, a node a component
// keeps across an await. A scope that disposes takes its build with it: a
// <For> row, a disposed createRoot, a retried suspend. A removed node keeps
// no focus, and the native tree's exits never free a node the renderer
// keeps. The parkedNodes stat counts every node of the detached subtrees a
// live owner holds; looseNodes those nothing holds, which must stay 0.

import { test, expect } from "@solidrt/test"
import type { TestApp } from "@solidrt/test"
import {
  children,
  createEffect,
  createMemo,
  createPortal,
  createRoot,
  createSignal,
  Errored,
  focusedNode,
  For,
  getFocusables,
  insertNode,
  Loading,
  setFocus,
  Show,
} from "@solidrt/core"
import type { Element } from "solid-js"

// How long the async reads below take: long enough that their landing is a
// later tick than the change that started them.
const LOAD_MS = 100
// Rows a <For> churn adds and drops.
const CHURN_ROWS = 40
// Suspend and resolve rounds the retry test runs.
const RETRY_ROUNDS = 3
// How long the wrapper's exit animation runs, and how far it slides out.
const EXIT_MS = 200
const EXIT_SLIDE = 80

let sleep = (ms: number) => new Promise<void>(resolve => setTimeout(resolve, ms))

interface NodeCounts {
  // Every node the native tree holds.
  live: number
  // Nodes of detached subtrees a live owner holds.
  parked: number
  // Nodes of detached subtrees nobody holds: what would leak.
  loose: number
}

function counts(app: TestApp): NodeCounts {
  let stats = app.stats() as {
    mountedNodes: number
    orphanNodes: number
    app: { parkedNodes: number; looseNodes: number }
  }
  return {
    live: stats.mountedNodes + stats.orphanNodes,
    parked: stats.app.parkedNodes,
    loose: stats.app.looseNodes,
  }
}

test("a nested <Errored> reset brings its content back, the same nodes, tappable", async app => {
  // Whether the effect throws on its next run: plain, so a reset recomputes
  // the effect without it throwing again.
  let armed = false
  function Content() {
    let [count, setCount] = createSignal(0)
    let [tick, setTick] = createSignal(0)
    createEffect(
      () => tick(),
      () => {
        if (armed) throw new Error("Content failed on purpose")
      },
    )
    return (
      <view flexDirection="column" gap={10}>
        <text>{`Count: ${count()}`}</text>
        <view width={120} height={40} onPointerDown={() => setCount(count() + 1)}>
          <text>Increment</text>
        </view>
        <view
          width={120}
          height={40}
          onPointerDown={() => {
            armed = true
            setTick(tick() + 1)
          }}
        >
          <text>Break</text>
        </view>
      </view>
    )
  }
  let root = await app.mount(() => (
    <view padding={20}>
      <Errored
        fallback={(_error, reset) => (
          <view width={120} height={40} onPointerDown={() => reset()}>
            <text>Reset</text>
          </view>
        )}
      >
        <Content />
      </Errored>
    </view>
  ))
  await app.tap(root.find({ text: "Increment" }))
  expect(root.find({ text: "Count: 1" }).visible).toBe(true)

  await app.tap(root.find({ text: "Break" }))
  await app.settle()
  expect(root.find({ text: "Reset" }).visible).toBe(true)
  expect(root.find({ text: "Count: 1" }).exists).toBe(false)
  // Later ticks pass with the content detached: the sweep has run.
  await app.frame(2)
  expect(counts(app).parked > 0).toBe(true)

  armed = false
  await app.tap(root.find({ text: "Reset" }))
  await app.settle()
  expect(root.find({ text: "Reset" }).exists).toBe(false)
  // The state survives: the boundary re-inserted the nodes it kept.
  expect(root.find({ text: "Count: 1" }).visible).toBe(true)
  await app.tap(root.find({ text: "Increment" }))
  expect(root.find({ text: "Count: 2" }).visible).toBe(true)
  expect(counts(app).loose).toBe(0)
})

test("the root error window is freed after a reset, the app's window kept", async app => {
  // The error window is built in the root boundary's fallback scope and
  // dropped by the root swap; its nodes go whichever comes first, the swap
  // or the fallback scope's disposal.
  let armed = false
  let root = await app.mount(() => {
    let [tick, setTick] = createSignal(0)
    createEffect(
      () => tick(),
      () => {
        if (armed) throw new Error("App failed on purpose")
      },
    )
    return (
      <view width={120} height={40} onPointerDown={() => setTick(tick() + 1)}>
        <text>Break</text>
      </view>
    )
  })
  await app.frame(2)
  let baseline = counts(app)
  for (let round = 0; round < 2; round++) {
    armed = true
    await app.tap(root.find({ text: "Break" }))
    await app.settle()
    expect(app.find({ text: "App failed on purpose" }).visible).toBe(true)
    armed = false
    await app.tap(app.find({ text: "Reset" }))
    await app.settle()
    await app.frame(2)
    expect(root.find({ text: "Break" }).visible).toBe(true)
    expect(counts(app)).toEqual(baseline)
  }
})

test("a <Loading on> re-arm shows the kept content again once the read lands", async app => {
  let root = await app.mount(() => {
    let [id, setId] = createSignal(1)
    let item = createMemo(async () => {
      let value = id()
      await sleep(LOAD_MS)
      return `Item ${value}`
    })
    return (
      <view padding={20}>
        <Loading on={id()} fallback={<text>Loading</text>}>
          <view flexDirection="column" gap={10}>
            <text>{item()}</text>
            <view width={120} height={40} onPointerDown={() => setId(id() + 1)}>
              <text>Next</text>
            </view>
          </view>
        </Loading>
      </view>
    )
  })
  await app.advance(LOAD_MS)
  await app.settle()
  expect(root.find({ text: "Item 1" }).visible).toBe(true)

  await app.tap(root.find({ text: "Next" }))
  await app.settle()
  expect(root.find({ text: "Loading" }).visible).toBe(true)
  expect(root.find({ text: "Next" }).exists).toBe(false)

  await app.advance(LOAD_MS)
  await app.settle()
  expect(root.find({ text: "Item 2" }).visible).toBe(true)
  await app.tap(root.find({ text: "Next" }))
  await app.advance(LOAD_MS)
  await app.settle()
  expect(root.find({ text: "Item 3" }).visible).toBe(true)
  expect(counts(app).loose).toBe(0)
})

test("a children()-resolved slot survives its wrapper going and coming back", async app => {
  // The probe beside the slot (the inspection AGENTS.md prescribes) keeps
  // the resolved memo observed while the wrapper is gone, so it keeps its
  // icon; with the slot as its only reader the lazy memo would go dormant
  // with the wrapper and build a fresh icon on the way back.
  let iconTaps = 0
  function Card(props: { icon: Element }) {
    let icon = children(() => props.icon)
    let [open, setOpen] = createSignal(true)
    return (
      <view flexDirection="column" gap={10} padding={20}>
        <view width={120} height={40} onPointerDown={() => setOpen(!open())}>
          <text>Toggle</text>
        </view>
        <text>{icon() == null ? "No icon" : "Has icon"}</text>
        <Show when={open()}>
          <view label="wrapper" padding={4}>
            {icon()}
          </view>
        </Show>
      </view>
    )
  }
  let root = await app.mount(() => (
    <Card icon={<view label="icon" width={40} height={40} onPointerDown={() => (iconTaps += 1)} />} />
  ))
  await app.tap(root.find({ label: "icon" }))
  expect(iconTaps).toBe(1)

  await app.tap(root.find({ text: "Toggle" }))
  await app.frame(2)
  expect(root.find({ label: "wrapper" }).exists).toBe(false)
  // The icon is parked, held by the slot's memo; the wrapper is gone.
  expect(counts(app).parked).toBe(1)

  await app.tap(root.find({ text: "Toggle" }))
  expect(root.find({ label: "wrapper" }).exists).toBe(true)
  expect(root.find({ text: "Has icon" }).visible).toBe(true)
  await app.tap(root.find({ label: "icon" }))
  expect(iconTaps).toBe(2)
  expect(counts(app)).toMatchObject({ parked: 0, loose: 0 })
})

test("a node a component keeps is inserted again after an await", async app => {
  let badgeTaps = 0
  let root = await app.mount(() => {
    let badge = (
      <view label="badge" width={40} height={40} onPointerDown={() => (badgeTaps += 1)}>
        <text>B</text>
      </view>
    )
    let [shown, setShown] = createSignal(true)
    return (
      <view flexDirection="column" gap={10} padding={20}>
        <view
          width={120}
          height={40}
          onPointerDown={async () => {
            setShown(false)
            await sleep(LOAD_MS)
            setShown(true)
          }}
        >
          <text>Blink</text>
        </view>
        <view label="slot" width={40} height={40}>
          {shown() ? badge : null}
        </view>
      </view>
    )
  })
  let before = counts(app)
  await app.tap(root.find({ text: "Blink" }))
  await app.frame(2)
  expect(root.find({ label: "badge" }).exists).toBe(false)
  // The whole parked subtree counts: the view, its <text> and the text's
  // run. Nothing was freed.
  expect(counts(app)).toEqual({ ...before, parked: 3 })

  await app.advance(LOAD_MS)
  await app.settle()
  await app.tap(root.find({ label: "badge" }))
  expect(badgeTaps).toBe(1)
  expect(counts(app)).toMatchObject({ parked: 0, loose: 0 })
})

test("a <For> churn and a disposed createRoot leave the node count where it was", async app => {
  let [rows, setRows] = createSignal<number[]>([])
  let [kept, setKept] = createSignal<Element>(null)
  let disposeKept = () => {}
  let root = await app.mount(() => (
    <view flexDirection="column" padding={20}>
      <view label="slot" width={40} height={40}>
        {kept()}
      </view>
      <For each={rows()}>
        {row => (
          <view height={4}>
            <text>{`Row ${row}`}</text>
          </view>
        )}
      </For>
    </view>
  ))
  await app.frame(2)
  let baseline = counts(app)
  expect(baseline).toMatchObject({ parked: 0, loose: 0 })

  setRows(Array.from({ length: CHURN_ROWS }, (_, i) => i))
  await app.frame(2)
  expect(root.find({ text: `Row ${CHURN_ROWS - 1}` }).exists).toBe(true)
  setRows(rows().filter(row => row % 2 === 0))
  await app.frame(2)
  setRows([])
  await app.frame(2)
  expect(counts(app)).toEqual(baseline)

  // Built in a root of its own (here unowned, as from a handler): it lives
  // until dispose, mounted or not.
  let node = createRoot(dispose => {
    disposeKept = dispose
    return <view label="kept" width={40} height={40} />
  })
  setKept(node)
  await app.frame(2)
  expect(root.find({ label: "kept" }).exists).toBe(true)
  setKept(null)
  await app.frame(2)
  expect(counts(app)).toMatchObject({ parked: 1, loose: 0 })
  setKept(node)
  await app.frame(2)
  expect(root.find({ label: "kept" }).exists).toBe(true)
  setKept(null)
  disposeKept()
  await app.frame(2)
  expect(counts(app)).toEqual(baseline)
})

test("a build above a pending read is freed on every retry", async app => {
  // The natural spelling: a shell element around a read that suspends. The
  // shell is built, the read throws to <Loading>, and the boundary retries
  // the scope when the read lands; the retried scope's first build goes
  // with its owner.
  let [round, setRound] = createSignal(0)
  function Shell() {
    let scene = createMemo(async () => {
      let value = round()
      await sleep(LOAD_MS)
      return `Scene ${value}`
    })
    return (
      <view label="shell" {...{ padding: 4 }}>
        <text>{scene()}</text>
      </view>
    )
  }
  let root = await app.mount(() => (
    <view padding={20}>
      <Loading on={round()} fallback={<text>Loading</text>}>
        <Shell />
      </Loading>
    </view>
  ))
  await app.advance(LOAD_MS)
  await app.settle()
  expect(root.find({ text: "Scene 0" }).visible).toBe(true)
  let first = counts(app)
  expect(first.loose).toBe(0)
  for (let i = 1; i <= RETRY_ROUNDS; i++) {
    setRound(i)
    await app.settle()
    await app.advance(LOAD_MS)
    await app.settle()
    expect(root.find({ text: `Scene ${i}` }).visible).toBe(true)
    expect(counts(app)).toEqual(first)
  }
})

test("a text node is freed when it is removed, whoever built it", async app => {
  // Where universal's insert creates a text node, and so which owner
  // getOwner() reports there (probed 2026-12-09 on @solidjs/universal
  // 2.0.1): a single string or number child is created in the insert
  // effect's APPLY phase. Its first run happens at creation, inside the
  // scope that called insert (the component's computation), so getOwner()
  // is that scope; later runs come from the effect queue, where getOwner()
  // is null. Strings inside an array child are created in the COMPUTE
  // phase (normalize), where getOwner() is the insert effect itself. The
  // first kind would park one dead node per insert site for the life of
  // its scope, since a removed text node is never inserted again (a new
  // string builds a new node), so a text node outlives no removal.
  let [label, setLabel] = createSignal<string | null>("First")
  let [words, setWords] = createSignal(["One", "Two"])
  let root = await app.mount(() => (
    <view padding={20}>
      <text label="label">{label()}</text>
      <text label="words">{words()}</text>
    </view>
  ))
  await app.frame(2)
  let baseline = counts(app)
  expect(baseline).toMatchObject({ parked: 0, loose: 0 })
  // The first text node, built in the component's scope, goes.
  setLabel(null)
  await app.frame(2)
  expect(counts(app)).toEqual({ ...baseline, live: baseline.live - 1 })
  // A later one, built from the queue, unowned, comes and goes.
  setLabel("Second")
  await app.frame(2)
  expect(root.find({ label: "label" }).text).toBe("Second")
  setLabel(null)
  await app.frame(2)
  expect(counts(app)).toEqual({ ...baseline, live: baseline.live - 1 })
  // An array's strings, built in the insert effect, are replaced in place.
  setWords(["Three"])
  await app.frame(2)
  expect(root.find({ label: "words" }).text).toBe("Three")
  expect(counts(app)).toEqual({ ...baseline, live: baseline.live - 2 })
})

test("a held transition keeps the old frame's nodes alive and tappable until the commit", async app => {
  // A guard, not a regression test: it passes on the tick-based sweep too,
  // and no shape was found where it fails. It pins what the lifetime rule
  // leans on: no `on`, so a change under a resolved <Loading> is held; the
  // new branch waits for its read while the old one stays on screen, and
  // the old branch's owner disposes at the commit, not before.
  let taps = 0
  let root = await app.mount(() => {
    let [id, setId] = createSignal(1)
    let item = createMemo(async () => {
      let value = id()
      await sleep(LOAD_MS)
      return value
    })
    return (
      <view flexDirection="column" gap={10} padding={20}>
        <view width={120} height={40} onPointerDown={() => setId(id() + 1)}>
          <text>Next</text>
        </view>
        <Loading fallback={<text>Loading</text>}>
          <Show when={item()} keyed>
            {value => (
              <view width={120} height={40} onPointerDown={() => (taps += 1)}>
                <text>{`Item ${value}`}</text>
              </view>
            )}
          </Show>
        </Loading>
      </view>
    )
  })
  await app.advance(LOAD_MS)
  await app.settle()
  let baseline = counts(app)

  await app.tap(root.find({ text: "Next" }))
  await app.frame(2)
  expect(root.find({ text: "Loading" }).exists).toBe(false)
  await app.tap(root.find({ text: "Item 1" }))
  expect(taps).toBe(1)

  await app.advance(LOAD_MS)
  await app.settle()
  expect(root.find({ text: "Item 1" }).exists).toBe(false)
  await app.tap(root.find({ text: "Item 2" }))
  expect(taps).toBe(2)
  expect(counts(app)).toEqual(baseline)
})

test("a removed node keeps no focus and leaves the focusables until it is back", async app => {
  // The break comes from the app's own work, not a tap: a tap would move
  // the focus itself.
  let armed = false
  let field!: { id: number }
  let [tick, setTick] = createSignal(0)
  function Content() {
    createEffect(
      () => tick(),
      () => {
        if (armed) throw new Error("Content failed on purpose")
      },
    )
    return <view label="field" ref={(el: { id: number }) => (field = el)} focusable width={120} height={40} />
  }
  let root = await app.mount(() => (
    <view padding={20}>
      <Errored
        fallback={(_error, reset) => (
          <view width={120} height={40} onPointerDown={() => reset()}>
            <text>Reset</text>
          </view>
        )}
      >
        <Content />
      </Errored>
    </view>
  ))
  setFocus(field.id)
  expect(focusedNode()).toBe(field.id)
  expect(getFocusables()).toContain(field.id)

  armed = true
  setTick(1)
  await app.settle()
  expect(root.find({ text: "Reset" }).visible).toBe(true)
  // Parked behind the fallback: kept, but neither focused nor reachable.
  expect(counts(app).parked > 0).toBe(true)
  expect(focusedNode()).toBe(null)
  expect(getFocusables()).not.toContain(field.id)

  armed = false
  await app.tap(root.find({ text: "Reset" }))
  await app.settle()
  expect(getFocusables()).toContain(field.id)
  setFocus(field.id)
  expect(focusedNode()).toBe(field.id)
})

test("inserting a node after it was freed throws a named error", async app => {
  let [slot, setSlot] = createSignal<Element>(null)
  let parent!: { id: number }
  await app.mount(() => (
    <view label="slot" ref={(el: { id: number }) => (parent = el)} width={40} height={40}>
      {slot()}
    </view>
  ))
  // Built here, outside any reactive scope: nothing holds it once removed.
  let loose = <view label="loose" width={20} height={20} />
  setSlot(loose)
  await app.frame(2)
  expect(app.find({ label: "loose" }).exists).toBe(true)
  setSlot(null)
  await app.frame(2)
  expect(counts(app)).toMatchObject({ parked: 0, loose: 0 })
  expect(() => insertNode(parent as never, loose as never)).toThrow(/^insertNode: <view> #\d+ was freed: the scope that built it disposed/)
})

test("a kept slot rides its wrapper's exit and is never freed with it", async app => {
  // The wrapper slides out on removal; the icon inside it is held by the
  // slot's memo (kept observed by the probe). Natively the icon is detached
  // from the exiting wrapper and rides its exit; the wrapper's free at the
  // settle must not take it.
  let iconTaps = 0
  let [open, setOpen] = createSignal(true)
  function Card(props: { icon: Element }) {
    let icon = children(() => props.icon)
    return (
      <view flexDirection="column" gap={10} padding={20}>
        <text>{icon() == null ? "No icon" : "Has icon"}</text>
        <Show when={open()}>
          <view label="wrapper" x={0} transition={{ x: { duration: EXIT_MS, exit: EXIT_SLIDE } }} padding={4}>
            {icon()}
          </view>
        </Show>
      </view>
    )
  }
  let root = await app.mount(() => (
    <Card icon={<view label="icon" width={40} height={40} onPointerDown={() => (iconTaps += 1)} />} />
  ))
  await app.settle()
  let baseline = counts(app)

  // Back before the exit settles: the exit is abandoned for the icon.
  setOpen(false)
  await app.frame(2)
  setOpen(true)
  await app.settle()
  await app.tap(root.find({ label: "icon" }))
  expect(iconTaps).toBe(1)

  // Back after the exit settled and freed the old wrapper.
  setOpen(false)
  await app.settle()
  expect(root.find({ label: "wrapper" }).exists).toBe(false)
  expect(counts(app)).toMatchObject({ parked: 1, loose: 0 })
  setOpen(true)
  await app.settle()
  await app.tap(root.find({ label: "icon" }))
  expect(iconTaps).toBe(2)
  expect(counts(app)).toEqual(baseline)
})

test("a portal whose mount target went first leaves the target alone at cleanup", async app => {
  let [targetShown, setTargetShown] = createSignal(true)
  let [portalOn, setPortalOn] = createSignal(false)
  let target!: { id: number }
  function Portaled() {
    return createPortal(<view label="portaled" width={20} height={20} />, target as never)
  }
  let root = await app.mount(() => (
    <view flexDirection="column" gap={10} padding={20}>
      <Show when={targetShown()}>
        <view label="target" ref={(el: { id: number }) => (target = el)} width={120} height={40} />
      </Show>
      <Show when={portalOn()}>
        <Portaled />
      </Show>
    </view>
  ))
  await app.frame(2)
  let baseline = counts(app)
  setPortalOn(true)
  await app.frame(2)
  expect(root.find({ label: "portaled" }).exists).toBe(true)
  // The target goes first: its free parks the portaled node, which the
  // portal's scope still holds.
  setTargetShown(false)
  await app.frame(2)
  expect(counts(app)).toMatchObject({ parked: 1, loose: 0 })
  // Then the portal's scope: its cleanup must not reach the freed target.
  // The target's <Show> shows its empty marker in the target's place.
  setPortalOn(false)
  await app.frame(2)
  expect(root.find({ label: "portaled" }).exists).toBe(false)
  expect(counts(app)).toEqual(baseline)
})
