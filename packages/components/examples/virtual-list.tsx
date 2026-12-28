// A list of 10,000 messages of one to six sentences in a VirtualList. No row has
// a known height, and only the rows near the viewport are mounted: the header
// shows which. A tour scrolls the list by itself:
//
//   - a glide over some screens of rows;
//   - a jump to a row far away, which lands on it although no row on the way
//     was ever measured;
//   - messages inserted ahead of the ones on the screen, which stay in place;
//   - a glide back up.
//
// Touch the list or turn the wheel to end the tour and scroll it yourself.
//
// Debug command (call_debug, or POST /__control__/debug?name=tour):
//   tour { on }   start or end the tour
import { createEffect, createSignal, render } from "@solidrt/core"
import type { Scroll, Virtualizer } from "@solidrt/core"
import { Text, View, VirtualList, Window, theme } from "@solidrt/components"
import { registerDebug } from "sol:dev"

const COUNT = 10_000
// Messages that one insert adds.
const INSERTED = 5
// How far a glide of the tour goes, px.
const GLIDE = 3000
// How far a jump of the tour goes, in rows. No divisor of COUNT, so that each
// round of the tour comes to other rows.
const JUMP = 3701
// The time between two steps of the tour, ms: a glide has come to rest.
const STEP_MS = 1500
// The most sentences in one message.
const MAX_SENTENCES = 6
const SENTENCES = [
  "The bridge opens at seven.",
  "Bring the blue folder, and the spare key that hangs behind the door.",
  "It rained.",
  "Two of the lamps in the hall are out again, so mind the step near the stairs.",
  "Nobody has seen the ladder since Tuesday.",
  "The parcel is with the neighbours.",
  "We can start as soon as the paint is dry.",
]

type Message = { id: number; text: string; added: boolean }

// The next id counts on, so that a message keeps its own.
let nextId = 0
let write = (added: boolean): Message => {
  let id = nextId++
  let sentences = Array.from(
    { length: 1 + ((id * 5) % MAX_SENTENCES) },
    (_, i) => SENTENCES[(id + i) % SENTENCES.length],
  )
  return { id, text: sentences.join(" "), added }
}

let [messages, setMessages] = createSignal(Array.from({ length: COUNT }, () => write(false)))
let [touring, setTouring] = createSignal(true)
let [step, setStep] = createSignal("Tour")
let [list, setList] = createSignal<Virtualizer>()
let [scroll, setScroll] = createSignal<Scroll>()

let tour: ((list: Virtualizer, scroll: Scroll) => string)[] = [
  (_, scroll) => {
    scroll.scrollBy({ y: GLIDE })
    return `Glide down by ${GLIDE} px`
  },
  (list) => {
    let index = (list.visible().start + JUMP) % messages().length
    list.scrollToIndex(index, { align: "start", behavior: "instant" })
    return `Jump to row ${index}`
  },
  (list) => {
    let at = list.visible().start
    let added = Array.from({ length: INSERTED }, () => write(true))
    setMessages((now) => now.toSpliced(at, 0, ...added))
    return `Insert ${INSERTED} messages ahead of row ${at}`
  },
  (_, scroll) => {
    scroll.scrollBy({ y: -GLIDE })
    return `Glide up by ${GLIDE} px`
  },
]

registerDebug("tour", ({ on }: { on: boolean }) => void setTouring(on))

function Row(props: { message: Message; index: number }) {
  return (
    <View
      layout={{ flexDirection: "row", gap: 12, padding: 12 }}
      style={{ backgroundColor: props.message.added ? theme.color.surfaceAlt : undefined }}
    >
      <Text variant="label" muted layout={{ width: 56 }}>{`${props.index}`}</Text>
      <Text layout={{ flex: 1 }}>{props.message.text}</Text>
    </View>
  )
}

function Status() {
  let range = (name: "mounted" | "visible") => {
    let { start, end } = list()?.[name]() ?? { start: 0, end: 0 }
    return `${name} ${start} to ${end - 1} (${end - start})`
  }
  return (
    <View layout={{ padding: 16, gap: 4 }} style={{ backgroundColor: theme.color.surface }}>
      <Text variant="title">{`${messages().length} messages`}</Text>
      <Text>{range("visible")}</Text>
      <Text>{range("mounted")}</Text>
      <Text muted>{touring() ? step() : "The tour is over"}</Text>
    </View>
  )
}

function App() {
  createEffect(touring, (on) => {
    if (!on) return
    let next = 0
    let timer = setInterval(() => {
      setStep(tour[next]!(list()!, scroll()!))
      next = (next + 1) % tour.length
    }, STEP_MS)
    return () => clearInterval(timer)
  })
  return (
    <Window
      title="Virtual list"
      layout={{ flexDirection: "column" }}
      style={{ backgroundColor: theme.color.background }}
    >
      <Status />
      <VirtualList
        each={messages()}
        keyed={(message) => message.id}
        layout={{ flex: 1 }}
        scrollRef={setScroll}
        virtualizerRef={setList}
        onPointerDown={() => setTouring(false)}
        onWheel={() => setTouring(false)}
      >
        {(message, index) => <Row message={message()} index={index()} />}
      </VirtualList>
    </Window>
  )
}

render(() => <App />)
