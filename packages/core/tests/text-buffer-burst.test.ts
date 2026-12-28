// createTextBuffer while asynchronous work is on its way: Solid holds a write
// back that shares its batch with one that the work depends on, and the edits
// of a burst (several in one task) still each see the one before. The work is
// let go by hand, so no test depends on how fast it is.

import { test, expect } from "@solidrt/test"
import { createMemo, createRenderEffect, createRoot, createSignal, flush } from "@solidjs/signals"
import { createTextBuffer } from "@solidrt/core/text-input"
import type { TextBuffer, TextBufferOptions } from "@solidrt/core/text-input"

// Rounds of letting work go, and the jobs run in each: more than the chain
// from a landed promise to the effect that shows it.
const LAND_ROUNDS = 4
const JOBS_PER_ROUND = 8

/** What the owner of a controlled value holds for an edit; undefined lets
 * the buffer hold the text from then on. */
type Owner = (next: string) => string | undefined

type Bench = {
  buffer: TextBuffer
  /** What an effect on the text was given, in order. */
  shown: string[]
  /** Writes the signal the asynchronous work reads, as a table's write does. */
  touch: () => void
  /** Lets all work land. */
  land: () => Promise<void>
}

/** A buffer beside asynchronous work that reads `touch`'s signal, and the
 * controlled value where `owner` keeps one: it gives the text to hold for an
 * edit. */
async function bench(options: { owner?: Owner; touchOnInput?: boolean } = {}): Promise<Bench> {
  let waiting: (() => void)[] = []
  let land = async () => {
    for (let round = 0; round < LAND_ROUNDS; round++) {
      waiting.splice(0).forEach((go) => go())
      for (let job = 0; job < JOBS_PER_ROUND; job++) await Promise.resolve()
      flush()
    }
  }
  let made = createRoot(() => {
    let [version, setVersion] = createSignal(0)
    let [held, setHeld] = createSignal<string | undefined>("s")
    let touch = () => void setVersion((v) => v + 1)
    let work = createMemo(async () => {
      let read = `${version()} ${held()}`
      await new Promise<void>((go) => void waiting.push(go))
      return read
    })
    createRenderEffect(work, () => {})
    let { owner, touchOnInput } = options
    let of: TextBufferOptions = owner
      ? { value: held, onInput: (next) => void setHeld(owner(next)) }
      : { defaultValue: "s", onInput: () => touchOnInput && touch() }
    let buffer = createTextBuffer(of)
    let shown: string[] = []
    createRenderEffect(buffer.value, (text) => void shown.push(text))
    return { buffer, shown, touch }
  })
  await land()
  return { ...made, land }
}

let type = (buffer: TextBuffer, text: string) => [...text].forEach((c) => buffer.insertText(c))

test("a write on its way with an edit does not lose the next one", async () => {
  let { buffer, shown, touch, land } = await bench()
  buffer.insertText("x")
  // As a query's table that was written: not flushed, so the next edit's
  // flush takes both.
  touch()
  type(buffer, "yz")
  expect(buffer.value()).toBe("sxyz")
  expect(buffer.caret()).toBe(4)
  // On the screen at once, not when the work lands.
  expect(shown).toEqual(["s", "sx", "sxy", "sxyz"])
  await land()
  expect(buffer.value()).toBe("sxyz")
  expect(shown.at(-1)).toBe("sxyz")
  expect(shown).not.toContain("sxz")
})

test("an onInput that starts work for every edit loses none", async () => {
  let { buffer, shown, land } = await bench({ touchOnInput: true })
  type(buffer, "xyz")
  expect(shown).toEqual(["s", "sx", "sxy", "sxyz"])
  buffer.deleteBackward()
  buffer.move("start")
  buffer.insertText("a")
  expect(buffer.value()).toBe("asxy")
  expect(buffer.selection()).toEqual({ anchor: 1, focus: 1 })
  await land()
  expect(buffer.value()).toBe("asxy")
  expect(buffer.caret()).toBe(1)
})

test("a controlled value that work reads too loses no edit", async () => {
  let { buffer, shown, land } = await bench({ owner: (next) => next })
  type(buffer, "xyz")
  expect(buffer.value()).toBe("sxyz")
  expect(shown).toEqual(["s", "sx", "sxy", "sxyz"])
  buffer.deleteBackward()
  expect(buffer.value()).toBe("sxy")
  await land()
  expect(buffer.value()).toBe("sxy")
})

test("the owner still decides what an edit gives while work is on its way", async () => {
  let upper = await bench({ owner: (next) => next.toUpperCase() })
  type(upper.buffer, "xy")
  expect(upper.buffer.value()).toBe("SXY")
  let short = await bench({ owner: (next) => next.slice(0, 2) })
  type(short.buffer, "xyz")
  expect(short.buffer.value()).toBe("sx")
  expect(short.buffer.caret()).toBe(2)
  let fixed = await bench({ owner: () => "s" })
  type(fixed.buffer, "xyz")
  expect(fixed.buffer.value()).toBe("s")
  expect(fixed.buffer.caret()).toBe(1)
  for (let { buffer, land } of [upper, short, fixed]) {
    let before = buffer.value()
    await land()
    expect(buffer.value()).toBe(before)
  }
})

test("an owner that lets go of the value during a burst leaves the text to the buffer", async () => {
  let { buffer, land } = await bench({ owner: () => undefined })
  type(buffer, "xyz")
  // The owner dropped the first edit with its value.
  expect(buffer.value()).toBe("yz")
  await land()
  expect(buffer.value()).toBe("yz")
})

test("what is computed from the text is of the latest one in the same task", async () => {
  let { buffer } = await bench({ touchOnInput: true })
  let length = createRoot(() => createMemo(() => buffer.value().length))
  type(buffer, "xyz")
  expect(length()).toBe(4)
})
