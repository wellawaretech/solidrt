// The stack frames `Error.prepareStackTrace` gets: what source maps need
// (file, line, column, function name) is there; a frame's function is not
// (`getFunction()` answers undefined, V8's answer for strict code), so a
// frame inside a built-in never hands app code a function of the runtime's
// own. The engine's frames have no `getThis`.
import { expect, test } from "flux:test"

type Site = {
  getFunction(): unknown
  getThis?: unknown
  getFunctionName(): string | null
  getFileName(): string | null
  getLineNumber(): number | null
}
type Prepare = (error: Error, sites: Site[]) => unknown
let errorClass = Error as unknown as { prepareStackTrace?: Prepare }

// The frames of what `run` throws.
function framesOf(run: () => void): Site[] {
  let frames: Site[] = []
  errorClass.prepareStackTrace = (_error, sites) => {
    frames = sites
    return "frames"
  }
  try {
    run()
  } catch (error) {
    void (error as Error).stack
  } finally {
    errorClass.prepareStackTrace = undefined
  }
  return frames
}

test("a failed brand check gives no frame's function", () => {
  let routes: [string, () => void][] = [
    ["URLSearchParams", () => URLSearchParams.prototype.entries.call({})],
    ["Headers", () => Headers.prototype.get.call({}, "a")],
    [
      "FormData",
      () => (FormData.prototype.append as (name: string, value: string) => void).call({}, "a", "b"),
    ],
    ["EventTarget", () => EventTarget.prototype.addEventListener.call(5 as never, "x", null)],
  ]
  for (let [name, route] of routes) {
    let frames = framesOf(route)
    expect(frames.length > 0).toBe(true)
    for (let frame of frames) {
      expect([name, frame.getFunction()]).toEqual([name, undefined])
      expect([name, frame.getThis]).toEqual([name, undefined])
    }
  }
})

test("getFunction is fixed on the frames' prototype", () => {
  let [frame] = framesOf(() => {
    throw new Error("x")
  })
  let prototype = Object.getPrototypeOf(frame)
  let descriptor = Object.getOwnPropertyDescriptor(prototype, "getFunction")
  expect([descriptor?.writable, descriptor?.configurable]).toEqual([false, false])
})

test("what a source map reads is still there", () => {
  function named() {
    throw new Error("x")
  }
  let [frame] = framesOf(named)
  expect(frame?.getFunctionName()).toBe("named")
  expect(typeof frame?.getFileName()).toBe("string")
  expect(typeof frame?.getLineNumber()).toBe("number")
})
