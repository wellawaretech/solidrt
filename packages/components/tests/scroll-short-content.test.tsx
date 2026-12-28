import { test, expect } from "@solidrt/test"
import { For, createSignal, getBoundingBox } from "@solidrt/core"
import type { Scroll } from "@solidrt/core"
import { ScrollView, VirtualList } from "../src/index.ts"

// The last row is replaced by one that has 10 px in the first layout round and
// its 200 px in the second: the content is short for a round.
let Late = (props: { late: boolean }) => {
  let [height, setHeight] = createSignal(10)
  return (
    <view onResize={(e) => props.late && setHeight(e.width)} height={props.late ? undefined : 200}>
      <view height={height()} />
    </view>
  )
}
for (let kind of ["ScrollView", "VirtualList", "VirtualList with an estimate"]) {
  for (let motion of ["rest", "wheel", "fling", "drag"]) {
    test(`${kind}, ${motion}: content that is short for one round keeps the offset`, async (app) => {
      let [items, setItems] = createSignal(
        Array.from({ length: 100 }, (_, i) => ({ i, late: false })),
      )
      let scroll!: Scroll
      let nodes = new Map<number, { id: number }>()
      let row = (item: { i: number; late: boolean }) => (
        <view ref={(n: { id: number }) => void nodes.set(item.i, n)}>
          <Late late={item.late} />
        </view>
      )
      let layout = { width: 200, height: 400 }
      await app.mount(() =>
        kind === "ScrollView" ? (
          <ScrollView scrollRef={(s) => (scroll = s)} layout={layout}>
            <For each={items()}>{row}</For>
          </ScrollView>
        ) : (
          <VirtualList
            each={items()}
            estimatedItemSize={kind === "VirtualList" ? undefined : 200}
            scrollRef={(s) => (scroll = s)}
            layout={layout}
          >
            {row}
          </VirtualList>
        ),
      )
      await app.settle()
      scroll.scrollTo({ y: Infinity, behavior: "instant" })
      await app.settle()
      scroll.scrollTo({ y: Infinity, behavior: "instant" })
      await app.settle()
      let end = scroll.offset().y
      if (motion !== "rest") {
        scroll.scrollBy({ y: -300, behavior: "instant" })
        await app.settle()
      }
      if (motion === "wheel")
        await app.input([{ type: "wheel", x: 10, y: 10, deltaX: 0, deltaY: 1000 }])
      if (motion === "fling" || motion === "drag") {
        await app.input([{ type: "pointer", action: "down", x: 10, y: 390 }])
        for (let y = 370; y >= 90; y -= 20) {
          await app.input([{ type: "pointer", action: "move", x: 10, y }])
          await app.frame()
        }
        if (motion === "fling") await app.input([{ type: "pointer", action: "up", x: 10, y: 90 }])
      }
      await app.frame(4)
      let dest = scroll.offset().y
      // Where row 98 is, less what the motion in flight still moves it.
      let place = () => getBoundingBox(nodes.get(98)!)!.y + scroll.position().y - scroll.offset().y
      let before = place()
      setItems([...items().slice(0, -1), { i: 99, late: true }])
      await app.frame()
      expect(Math.round(place() - before)).toBe(0)
    })
  }
}
