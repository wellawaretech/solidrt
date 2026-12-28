// createDocumentBuffer while asynchronous work holds its writes back: the
// text, the runs and the blocks stay of one document through a burst of edits
// (see text-buffer-burst.test.ts in core).

import { test, expect } from "@solidrt/test"
import { createMemo, createRenderEffect, createRoot, createSignal, flush } from "@solidjs/signals"
import { createDocumentBuffer, plainDocument } from "../src/index.ts"
import type { Document, DocumentBuffer } from "../src/index.ts"

// Jobs run for the first work to land.
const JOBS = 8

/** A document as text[start-end:keys ...], and its paragraph count. */
function outline({ text, runs, blocks }: Document): string {
  let styled = runs.map((r) => `${r.start}-${r.end}:${Object.keys(r.attributes).join("+")}`)
  return `${JSON.stringify(text)} [${styled.join(" ")}] ${blocks.length}`
}

/** A buffer whose every edit starts work that never lands. */
async function held(controlled: boolean): Promise<DocumentBuffer> {
  let first: (() => void) | undefined
  let buffer = createRoot(() => {
    let [value, setValue] = createSignal<Document>(plainDocument("a"))
    let [version, setVersion] = createSignal(0)
    let work = createMemo(async () => {
      let read = [version(), value()]
      await new Promise<void>((go) => void (first ??= go))
      return read
    })
    createRenderEffect(work, () => {})
    return createDocumentBuffer(
      controlled
        ? { value, onInput: (next) => void setValue(next) }
        : { defaultValue: plainDocument("a"), onInput: () => void setVersion((v) => v + 1) },
    )
  })
  flush()
  first?.()
  for (let job = 0; job < JOBS; job++) await Promise.resolve()
  flush()
  return buffer
}

for (let controlled of [false, true]) {
  test(`text and formatting stay of one document in a burst, ${controlled ? "controlled" : "uncontrolled"}`, async () => {
    let buffer = await held(controlled)
    let steps: string[] = []
    let step = (edit: () => void) => {
      edit()
      steps.push(outline(buffer.document()))
    }
    step(() => buffer.format({ bold: true }))
    expect(buffer.attributes()).toEqual({ bold: true })
    step(() => buffer.insertText("B"))
    step(() => buffer.insertText("C"))
    step(() => buffer.format({ bold: null }))
    step(() => buffer.insertText("d"))
    step(() => buffer.insertText("\n"))
    step(() => buffer.insertText("e"))
    step(() => buffer.deleteBackward())
    expect(steps).toEqual([
      '"a" [0-1:] 1',
      '"aB" [0-1: 1-2:bold] 1',
      '"aBC" [0-1: 1-3:bold] 1',
      '"aBC" [0-1: 1-3:bold] 1',
      '"aBCd" [0-1: 1-3:bold 3-4:] 1',
      '"aBCd\\n" [0-1: 1-3:bold 3-5:] 2',
      '"aBCd\\ne" [0-1: 1-3:bold 3-6:] 2',
      '"aBCd\\n" [0-1: 1-3:bold 3-5:] 2',
    ])
    expect(buffer.value()).toBe("aBCd\n")
    buffer.setSelection(0, 1)
    buffer.format({ italic: true })
    expect(outline(buffer.document())).toBe('"aBCd\\n" [0-1:italic 1-3:bold 3-5:] 2')
  })
}
