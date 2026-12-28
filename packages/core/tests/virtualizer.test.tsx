// createVirtualizer without VirtualList: a skin of plain views, as the docs
// of the function describe one, and the option that only such a skin gives a
// key of its own choice (`pinned`).

import { test, expect } from "@solidrt/test"
import {
  createScroll,
  createSignal,
  createVirtualizer,
  For,
  getBoundingBox,
  untrack,
} from "@solidrt/core"
import type { Scroll, Virtualizer } from "@solidrt/core"
import type { TestApp } from "@solidrt/test"

const VIEW = 200
const COUNT = 5000
const FAR = 3000

type Node = { id: number }

let height = (item: number) => 20 + ((item * 13) % 30)

/** A list of numbers in a skin of its own. */
async function mounted(app: TestApp) {
  let [items, setItems] = createSignal(Array.from({ length: COUNT }, (_, i) => i))
  let [pinned, setPinned] = createSignal<number | undefined>(undefined)
  let nodes = new Map<unknown, Node>()
  let scroll!: Scroll
  let list!: Virtualizer
  await app.mount(() => {
    let view: Node | undefined
    let content: Node | undefined
    scroll = createScroll(
      () => view,
      () => content,
    )
    list = createVirtualizer(scroll, {
      count: () => items().length,
      key: (index) => items()[index],
      pinned,
    })
    return (
      <view
        ref={(n: Node) => (view = n)}
        width={100}
        height={VIEW}
        overflow="hidden"
        scrollY={scroll.offset().y}
        onScroll={list.scrolled}
      >
        <view ref={(n: Node) => (content = n)} flexShrink={0}>
          <For each={list.rows()}>
            {(row) => {
              let { key } = row
              return (
                <view
                  ref={(n: Node) => void nodes.set(key, n)}
                  height={height(key as number)}
                  flexShrink={0}
                  marginTop={row.gap}
                  onResize={(size) => list.resized(key, size.height)}
                />
              )
            }}
          </For>
          <view height={list.tail()} flexShrink={0} />
        </view>
      </view>
    )
  })
  await app.settle()
  let topOf = (key: number) => getBoundingBox(nodes.get(key)!)?.y
  return { items, setItems, setPinned, scroll, list, topOf }
}

let keysOf = (list: Virtualizer) => list.rows().map((row) => row.key as number)

test("a skin of plain views shows the rows that a scroll comes to, where rowBox says", async (app) => {
  let { scroll, list, topOf } = await mounted(app)
  list.scrollToIndex(FAR, { align: "start", behavior: "instant" })
  await app.settle()
  let { start, end } = list.visible()
  expect(start).toBe(FAR)
  expect(end - start < 12).toBe(true)
  for (let index = start; index < end; index++) {
    let box = list.rowBox(index)
    expect(box.measured).toBe(true)
    expect(box.size).toBe(height(index))
    expect(Math.abs(topOf(index)! - (box.start - scroll.offset().y)) < 0.1).toBe(true)
  }
})

test("a pinned row is mounted with its neighbours wherever it is, and goes with its key", async (app) => {
  let { items, setItems, setPinned, list } = await mounted(app)
  let { start, end } = list.mounted()
  let inWindow = keysOf(list)
  expect(inWindow.length).toBe(end - start)

  setPinned(FAR)
  await app.settle()
  expect(keysOf(list)).toEqual([...inWindow, FAR - 1, FAR, FAR + 1])
  expect(list.mounted()).toEqual({ start, end })

  // Ahead of it, and out of view: the key is the same row at another index.
  setItems(items().filter((item) => item < 1000 || item >= 1010))
  await app.settle()
  expect(
    list
      .rows()
      .slice(-3)
      .map(({ key, index }) => [key, index]),
  ).toEqual([
    [FAR - 1, FAR - 11],
    [FAR, FAR - 10],
    [FAR + 1, FAR - 9],
  ])

  setItems(items().filter((item) => item !== FAR))
  await app.settle()
  expect(keysOf(list)).toEqual(inWindow)

  // At the ends of the data there is one neighbour.
  setPinned(COUNT - 1)
  await app.settle()
  expect(keysOf(list)).toEqual([...inWindow, COUNT - 2, COUNT - 1])
})

test("a pinned row that comes into the window from afar does not hold the rows in view", async (app) => {
  let { setPinned, scroll, list, topOf } = await mounted(app)
  setPinned(FAR)
  await app.settle()
  // To a row a little ahead of it. The rows between have an estimate until this
  // frame measures them, and the first one stays where the jump put it.
  let { start, measured } = list.rowBox(FAR - 5)
  expect(measured).toBe(false)
  scroll.scrollTo({ y: start, behavior: "instant" })
  for (let i = 0; i < 3; i++) {
    await app.frame()
    expect(Math.abs(topOf(FAR - 5)!) < 0.1).toBe(true)
  }
})

test("a glide that starts as a row is pinned goes where it was sent, when the row is not there", async (app) => {
  let { setPinned, scroll, list, topOf } = await mounted(app)
  list.scrollToIndex(1000, { align: "start", behavior: "instant" })
  await app.settle()
  setPinned(FAR)
  scroll.scrollBy({ y: 150, behavior: "smooth" })
  await app.settle()
  expect(Math.abs(topOf(1000)! + 150) < 0.1).toBe(true)
})
