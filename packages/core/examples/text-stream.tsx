// Streamed text: one long <text> that grows by a few words at a time, the
// shape of a chat answer, a log or live captions. A timer appends words every
// half second and the scroll view follows the end. Two forms of the same
// content: "one" puts it all in one <text>; "blocks" puts each paragraph in a
// <text> of its own under a <For>, where only the last block changes.
//
// A header taller than the viewport sits above the text, so scrollTo(0) moves
// the text fully out of view.
//
// Debug commands (call_debug, or POST /__control__/debug?name=<cmd>):
//   seed { words }     set a text of that many words, in paragraphs of about 80
//   append { n }       append n words once
//   auto { on }        start or stop the timer
//   mode { value }     "one" or "blocks"
//   follow { on }      keep the view at the end after each change
//   scrollTo { y }     scroll to an offset (clamped)
//   pulse { on }       repaint the background every frame (an unrelated
//                      change, to measure what drawing the text costs)
//   wrap { value }     textWrap on the text: "wrap", "balance" or "pretty"
//   sweep { px, frames }  scroll by px every frame for that many frames
//   state              the current word count, mode, offset and range, and
//                      textTop: the offset at which the text starts
import {
  render,
  For,
  Show,
  createPan,
  createScroll,
  createSignal,
  createEffect,
  onFrame,
  untrack,
} from "@solidrt/core"
import type { WheelEvent } from "@solidrt/core"
import { registerDebug } from "sol:dev"

// Words per paragraph.
const PARAGRAPH_WORDS = 80
// Words the timer appends per tick.
const TICK_WORDS = 3
// Milliseconds between timer ticks.
const TICK_MS = 500
// Words in the text at startup.
const START_WORDS = 1000
// Width of the text column, fixed so that every device breaks the same lines.
const COLUMN_WIDTH = 400
// Height of the header block; taller than any viewport.
const HEADER_HEIGHT = 4000
// Padding of the scrolled content and the gap between the header and the text.
const CONTENT_PADDING = 16
const CONTENT_GAP = 16
const SYLLABLES = [
  "ka",
  "lo",
  "mi",
  "ren",
  "to",
  "va",
  "sel",
  "dor",
  "pi",
  "nu",
  "tar",
  "el",
  "bo",
  "ris",
  "fen",
  "ga",
]
// Multiplier and increment of the word generator (a 32-bit LCG).
const LCG_MUL = 1664525
const LCG_ADD = 1013904223
const LCG_SEED = 12345
// Most syllables in one word.
const MAX_SYLLABLES = 3
// The two background colors the pulse alternates between.
const BACKGROUNDS = ["#141a24", "#151b25"]

type Mode = "one" | "blocks"
type Wrap = "wrap" | "balance" | "pretty"

let rng = LCG_SEED
let nextRandom = () => {
  rng = (Math.imul(rng, LCG_MUL) + LCG_ADD) >>> 0
  return rng
}
let word = () => {
  let count = 1 + (nextRandom() % MAX_SYLLABLES)
  let w = ""
  for (let i = 0; i < count; i++) w += SYLLABLES[nextRandom() % SYLLABLES.length]
  return w
}

// The content as paragraphs; the last one grows.
let [blocks, setBlocks] = createSignal<string[]>([])
let [mode, setMode] = createSignal<Mode>("one")
let [follow, setFollow] = createSignal(true)
let [running, setRunning] = createSignal(false)
let [pulsing, setPulsing] = createSignal(false)
let [background, setBackground] = createSignal(0)
let [wrap, setWrap] = createSignal<Wrap>("wrap")
let wordCount = 0
let lastWords = 0

let addWords = (list: string[], n: number) => {
  let next = list.slice()
  for (let i = 0; i < n; i++) {
    if (next.length === 0 || lastWords >= PARAGRAPH_WORDS) {
      next.push(word())
      lastWords = 1
    } else {
      next[next.length - 1] += " " + word()
      lastWords++
    }
    wordCount++
  }
  return next
}

let seed = (words: number) => {
  rng = LCG_SEED
  wordCount = 0
  lastWords = 0
  setBlocks(addWords([], words))
}
let append = (n: number) => setBlocks(addWords(blocks(), n))

seed(START_WORDS)

let scroll: ReturnType<typeof createScroll> | undefined

registerDebug("seed", (args?: { words?: number }) => {
  seed(args?.words ?? START_WORDS)
  return { words: wordCount }
})
registerDebug("append", (args?: { n?: number }) => {
  append(args?.n ?? TICK_WORDS)
  return { words: wordCount }
})
registerDebug("auto", (args?: { on?: boolean }) => {
  setRunning(args?.on ?? true)
  return { on: args?.on ?? true }
})
registerDebug("mode", (args?: { value?: Mode }) => {
  let value = args?.value
  if (value !== "one" && value !== "blocks")
    throw new TypeError('mode: value must be "one" or "blocks"')
  setMode(value)
  return { mode: value }
})
registerDebug("follow", (args?: { on?: boolean }) => {
  setFollow(args?.on ?? true)
  return { follow: args?.on ?? true }
})
registerDebug("scrollTo", (args?: { y?: number }) => {
  scroll?.scrollTo({ y: args?.y ?? 0, behavior: "instant" })
  return { y: args?.y ?? 0 }
})
registerDebug("pulse", (args?: { on?: boolean }) => {
  setPulsing(args?.on ?? true)
  return { on: args?.on ?? true }
})
registerDebug("wrap", (args?: { value?: Wrap }) => {
  let value = args?.value
  if (value !== "wrap" && value !== "balance" && value !== "pretty") {
    throw new TypeError('wrap: value must be "wrap", "balance" or "pretty"')
  }
  setWrap(value)
  return { wrap: value }
})
// The running sweep's stop, so a second sweep replaces the first.
let stopSweep: (() => void) | undefined
registerDebug("sweep", (args?: { px?: number; frames?: number }) => {
  let px = args?.px ?? 0
  let left = args?.frames ?? 0
  stopSweep?.()
  setFollow(false)
  let stop = onFrame(() => {
    scroll?.scrollBy({ y: px })
    left--
    if (left <= 0) stop()
  })
  stopSweep = stop
  return { px, frames: args?.frames ?? 0 }
})
registerDebug("state", () => ({
  words: wordCount,
  paragraphs: blocks().length,
  mode: mode(),
  wrap: wrap(),
  follow: follow(),
  running: running(),
  offset: scroll?.offset(),
  range: scroll?.range(),
  textTop: CONTENT_PADDING + HEADER_HEIGHT + CONTENT_GAP,
}))

function App() {
  let viewport: { id: number } | undefined
  let content: { id: number } | undefined
  let s = createScroll(
    () => viewport,
    () => content,
  )
  scroll = s

  // Follow the end: when the content grows and following is on, scroll to it.
  createEffect(
    () => (follow() ? s.range().y : -1),
    (y) => {
      // scrollTo reads the current offset; that read is not a dependency.
      if (y >= 0) untrack(() => s.scrollTo({ y, behavior: "instant" }))
    },
  )

  // The timer runs while `running` is on.
  createEffect(running, (on) => {
    if (!on) return
    let timer = setInterval(() => append(TICK_WORDS), TICK_MS)
    return () => clearInterval(timer)
  })

  // The pulse flips the background color every frame while it is on.
  createEffect(pulsing, (on) => {
    if (!on) return
    let phase = 0
    return onFrame(() => {
      phase = (phase + 1) % BACKGROUNDS.length
      setBackground(phase)
    })
  })

  let onWheel = (e: WheelEvent) => {
    setFollow(false)
    s.scrollBy({ y: e.deltaY })
  }

  // A touch drag scrolls the same way (no fling: the offset is not animated).
  let pan = createPan({
    axis: "vertical",
    onPanStart: () => setFollow(false),
    onPanMove: (_dx, dy) => s.scrollBy({ y: -dy }),
  })

  return (
    <window>
      <d-rect color={BACKGROUNDS[background()]} />
      <view
        ref={(n: { id: number }) => (viewport = n)}
        flexGrow={1}
        overflow="hidden"
        label="viewport"
        scrollY={s.offset().y}
        onWheel={onWheel}
        onPointerDown={pan.handlers.onPointerDown}
        onPointerMove={pan.handlers.onPointerMove}
        onPointerUp={pan.handlers.onPointerUp}
        onPointerCancel={pan.handlers.onPointerCancel}
      >
        <view
          ref={(n: { id: number }) => (content = n)}
          flexShrink={0}
          padding={CONTENT_PADDING}
          gap={CONTENT_GAP}
          alignItems="flex-start"
        >
          <view width={COLUMN_WIDTH} height={HEADER_HEIGHT} justifyContent="flex-end" padding={12}>
            <d-rect radius={8} color="#243047" />
            <text color="#8fa3c0">Header block. The text starts below.</text>
          </view>
          <Show
            when={mode() === "one"}
            fallback={
              <view width={COLUMN_WIDTH} gap={0}>
                <For each={blocks()} keyed={false}>
                  {(block) => (
                    <text
                      color="#e6ecf5"
                      fontSize={16}
                      lineHeight={1.4}
                      textWrap={wrap()}
                      label="block"
                    >
                      {block()}
                    </text>
                  )}
                </For>
              </view>
            }
          >
            <text
              width={COLUMN_WIDTH}
              color="#e6ecf5"
              fontSize={16}
              lineHeight={1.4}
              textWrap={wrap()}
              label="stream"
            >
              {blocks().join("\n")}
            </text>
          </Show>
        </view>
      </view>
    </window>
  )
}

render(() => <App />)
