// Debug commands under sol test: `app.debug` calls what the app registered
// through `registerDebug` of `sol:dev`, and the documented lifetime (register
// at a screen's mount, unregister in its onCleanup) holds through the
// engine's teardown. The unregister a cleanup holds is a native function
// alive when the engine ends; it must not keep the command's function from
// being finalized, or the teardown aborts the process on the runtime's leak
// check (a reload killed the client that way). The run completing is the
// assertion for that; the test after it reads the same engine state afresh.
// An async command is awaited the way `until` waits: work in flight lands
// with no app time passing, frames run for a timer it waits on, a rejection
// is the error, and a promise that never settles fails at the cap.

import { serve } from "flux:http"
import { test, expect } from "../src/index.ts"
import { createSignal, onCleanup, Show } from "@solidrt/core"
import { registerDebug } from "sol:dev"

// More app time than the one frame `app.debug` runs after the command,
// less than a wait that stepped frames for the fetch would pass.
const ONE_FRAME_BOUND_MS = 50
// How long the timer-backed command waits, in app time.
const TIMER_MS = 200
// The cap for the command that never settles: short, so the test is.
const STUCK_MAX_MS = 100

function Screen() {
  let un = registerDebug("answer", () => 42)
  onCleanup(un)
  return <view flex={1} />
}

test("a command registered at mount answers, and its cleanup-held unregister survives teardown", async app => {
  await app.mount(() => <Screen />)
  expect(await app.debug("answer")).toBe(42)
  await app.frame(3)
})

test("the unregister removes the command when the screen unmounts", async app => {
  let [shown, setShown] = createSignal(true)
  await app.mount(() => (
    <Show when={shown()}>
      <Screen />
    </Show>
  ))
  expect(await app.debug("answer")).toBe(42)
  setShown(false)
  await app.frame()
  await expect(app.debug("answer")).rejects.toThrow("no debug command 'answer'")
})

test("an async command is awaited across a fetch, with no app time passing", async app => {
  let server = serve({ port: 0, host: "127.0.0.1", fetch: () => new Response("loaded") })
  registerDebug("load", async () => {
    let response = await fetch(`http://127.0.0.1:${server.port}/`)
    return { body: await response.text() }
  })
  await app.mount(() => <view flex={1} />)
  let before = app.time
  expect(await app.debug("load")).toEqual({ body: "loaded" })
  expect(app.time - before).toBeLessThan(ONE_FRAME_BOUND_MS)
  server.close()
})

test("an async command waiting on a timer runs frames until it fires", async app => {
  registerDebug("later", async () => {
    await new Promise<void>(resolve => setTimeout(() => resolve(), TIMER_MS))
    return "fired"
  })
  await app.mount(() => <view flex={1} />)
  let before = app.time
  expect(await app.debug("later")).toBe("fired")
  expect(app.time - before).toBeGreaterThanOrEqual(TIMER_MS)
})

test("an async command's rejection is the error", async app => {
  registerDebug("broken", async () => {
    await null
    throw new Error("seeding failed")
  })
  await app.mount(() => <view flex={1} />)
  await expect(app.debug("broken")).rejects.toThrow("seeding failed")
})

test("a command whose promise never settles fails at the cap", async app => {
  // Kept referenced, so it stays pending rather than being collected.
  let kept: Promise<unknown>[] = []
  registerDebug("stuck", () => {
    let pending = new Promise(() => {})
    kept.push(pending)
    return pending
  })
  await app.mount(() => <view flex={1} />)
  await expect(app.debug("stuck", undefined, { maxMs: STUCK_MAX_MS })).rejects.toThrow(
    `command 'stuck' returned a Promise that did not settle within ${STUCK_MAX_MS} ms of app time`,
  )
})

test("a command whose promise nothing references fails at once", async app => {
  registerDebug("orphan", async () => {
    await new Promise(() => {})
  })
  await app.mount(() => <view flex={1} />)
  let before = app.time
  await expect(app.debug("orphan")).rejects.toThrow("command 'orphan' returned a Promise that can never settle")
  expect(app.time - before).toBeLessThan(ONE_FRAME_BOUND_MS)
})
