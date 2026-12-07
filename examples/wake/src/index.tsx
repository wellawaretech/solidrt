// The window side of the wake example. The background entry
// (src/background.ts, `solidrt.background`) runs on every wake in an engine
// of its own and stores the wake in last-wake.json; this window shows the
// stored wake, and reads it again when the runtime notifies it with a plain
// `wake` event (a wake handled beside the running window). "Pick a document"
// stores a picked document's location for the next wake to open (on Android
// a content:// URI, which a windowless run reads through the application
// context).
import { createSignal } from "solid-js"
import { render, safeArea } from "@solidrt/core"
import { on } from "sol:events"
import { file } from "flux:fs"
import { openFiles } from "flux:dialog"

// What the background entry writes and this window reads, relative to the
// app's data folder.
const LAST_WAKE_FILE = "last-wake.json"
const DOCUMENT_FILE = "document.txt"
// The spacing and text sizes of the screen.
const GAP = 16
const PADDING = 24
const BUTTON_PADDING = 12
const BUTTON_RADIUS = 8
const TITLE_SIZE = 24
// A wake handled beside the window: the background entry stores it while
// the window is notified, so the file is read again once it can have landed.
const REREAD_DELAY_MS = 500

let [lastWake, setLastWake] = createSignal("No wake stored yet")
let [notified, setNotified] = createSignal(0)
let [documentPath, setDocumentPath] = createSignal("No document picked")

async function readLastWake() {
  let stored = file(LAST_WAKE_FILE)
  if (!(await stored.exists())) return
  let { reason, data, at } = JSON.parse(await stored.text())
  let extras = Object.entries(data as Record<string, string>)
    .map(([key, value]) => `${key}=${value}`)
    .join(" ")
  setLastWake(`${reason} ${extras} at ${new Date(at).toLocaleTimeString()}`)
}

async function pickDocument() {
  let [picked] = await openFiles()
  if (!picked) return
  await file(DOCUMENT_FILE).write(picked.path)
  setDocumentPath(picked.path)
}

readLastWake()
on("wake", () => {
  setNotified((n) => n + 1)
  setTimeout(readLastWake, REREAD_DELAY_MS)
})

function App() {
  return (
    <window>
      <view
        flex={1}
        gap={GAP}
        padding={PADDING}
        paddingTop={safeArea().top + PADDING}
        paddingBottom={safeArea().bottom + PADDING}
        justifyContent="center"
      >
        <text fontSize={TITLE_SIZE}>Last wake</text>
        <text>{lastWake()}</text>
        <text>Wake notifications: {notified()}</text>
        <view
          padding={BUTTON_PADDING}
          clipRadius={BUTTON_RADIUS}
          alignSelf="flex-start"
          onPointerDown={() => void pickDocument()}
        >
          <rect detached color="#3a6ea5" />
          <text color="#ffffff">Pick a document</text>
        </view>
        <text>{documentPath()}</text>
      </view>
    </window>
  )
}

render(() => <App />)
