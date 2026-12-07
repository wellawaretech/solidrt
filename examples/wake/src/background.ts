// The background entry (solidrt.background): plain TypeScript over the flux
// modules, no Solid and no window. On every wake the runtime runs it in a
// JavaScript engine of its own: with no window at all (the windowless host:
// an Android broadcast into a stopped app, `solidrt --windowless`), or beside
// the window while the app runs. The `wake` event is sticky here, so the
// handler registered at the top level gets the run's one wake at once. The
// run ends when nothing is pending, on exit(), or at the deadline.
//
// The handler logs the wake, reads the facilities a windowless process must
// answer without aborting (the locale, the availability facts, a haptic, a
// document the window stored), and stores the wake for the window to show.
// `data.mode` picks how the run ends, for the exit codes of the command
// line: "interval" never goes idle (the deadline ends it, code 3), "throw"
// fails (code 1), "exit" ends it at once (code 0); anything else lets it end
// on its own (code 0).
import { on, type Wake } from "sol:events"
import { exit } from "sol:app"
import { file } from "flux:fs"
import { feedback, feedbackSupport } from "flux:haptics"

// Where the last wake is stored, relative to the app's data folder (the
// window reads it from there).
const LAST_WAKE_FILE = "last-wake.json"
// Where the window stores the document it picked (a content:// URI on
// Android), for a wake to open.
const DOCUMENT_FILE = "document.txt"
// How often the "interval" mode ticks: a timer that keeps the run alive.
const INTERVAL_MS = 500

async function readDocument() {
  let stored = file(DOCUMENT_FILE)
  if (!(await stored.exists())) return
  let location = (await stored.text()).trim()
  try {
    let text = await file(location).text()
    console.log(`document: ${location} read, ${text.length} characters`)
  } catch (e) {
    console.log(`document: ${location} not read: ${e}`)
  }
}

async function handle({ reason, data }: Wake) {
  let extras = Object.entries(data)
    .map(([key, value]) => `${key}=${value}`)
    .join(" ")
  console.log(`wake: reason=${reason} ${extras}`)
  console.log(`languages: ${navigator.languages.join(", ")}`)
  let facts = ["link", "dialog", "share", "haptics"].map((name) => `${name}=${Flux.availability(name)}`)
  console.log(`availability: ${facts.join(" ")}`)
  // feedback() reports nothing back (a no-op where nothing plays), so the
  // log says what was asked and what this device plays for it.
  try {
    feedback("selection")
    let support = feedbackSupport()
    let plays = support.actuator && support.intents.selection !== "none"
    console.log(`haptic: selection asked; ${plays ? `plays (${support.intents.selection})` : "nothing plays here"}`)
  } catch (e) {
    console.log(`haptic: ${e}`)
  }
  await readDocument()
  await file(LAST_WAKE_FILE).write(JSON.stringify({ reason, data, at: Date.now() }))
  console.log(`wake: stored in ${LAST_WAKE_FILE}`)
  switch (data.mode) {
    case "interval":
      setInterval(() => console.log("wake: still running"), INTERVAL_MS)
      break
    case "throw":
      throw new Error("the wake handler failed on purpose (mode=throw)")
    case "exit":
      console.log("wake: exit()")
      exit()
      break
  }
}

// A rejection of the handler is reported as uncaught: the run fails (exit
// code 1 on the command line).
on("wake", handle)
