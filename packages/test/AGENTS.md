# @solidrt/test - agent notes

Tests for a SolidRT app: `test` registers one and hands it the app under
test, `expect` asserts. A devDependency of every app and a peer of
@solidrt/core. This file is the API; the method (what to test at which
layer, when to `settle`, how to read a failure) is @solidrt/cli
agents/testing.md.

- A test file is `tests/<name>.test.tsx`, run with `bun run sol test`. It
  imports `test` and `expect` from `@solidrt/test`; every test gets
  the app under test and an engine of its own:

  ```tsx
  import { test, expect } from "@solidrt/test"

  test("a tap increments", async app => {
    let counter = await app.mount(() => <Counter />)
    await app.tap(counter.find({ text: "Increment" }))
    expect(counter.find({ text: "1" }).visible).toBe(true)
  })
  ```

- `app.mount(ui)` takes what `render` takes (content is put in a window of
  its own) and returns a locator for the window; `app.load(() =>
  import("../src/index.tsx"))` starts a whole entry instead. Once per test.
- A mount that throws (a contradicting prop, a component that throws while
  it builds) puts up the error window in place of the app. `mount` still
  resolves, but its locator is the hidden app window, not the error. To
  assert the throw, mount with `app.mountFails(ui)`
  instead: it resolves to the error the error window shows, and rejects
  when the app mounted without one.

  ```tsx
  let error = await app.mountFails(() => <Scene width={64} height={64} renderScale={2} />)
  expect(error.message).toContain("renderScale")
  ```
- Name a node by what the user sees, `find({ text: "Save" })`; by its
  `label` prop where it shows no text, `find({ label: "sidebar" })`
  (`label` is on every element, a stable name and nothing else); or hold a
  ref, `let box = app.ref()` with `<view ref={box} />`. A string matches
  exactly, a RegExp a part; `kind` narrows. A locator is resolved each time
  it is used and names exactly one node: reading through one that matches
  none or several throws (the message lists the texts and labels that are
  there), `findAll` returns them all, `.exists` never throws.
- Read `.text`, `.box` (painted, window coordinates), `.props` (off-default,
  JSX names), `.visible` (painted where a user could see it: not clipped
  away by a scrolling or hidden-overflow ancestor or the window, not faded
  to 0, displayed, mounted; a span with some of its glyphs laid out) and
  `.record` (the `/tree` record). A label painted outside the frame it is
  hit in is visible, but a tap on it throws.
- Input is the real pipeline: `app.tap(locator)`, `app.drag(from, to, {
  durationMs })`, `app.key("Enter")`, `app.type("text")` (to the focused
  node), `app.back()` (the user's back, into the `onBack` stack),
  `app.input([...])` for raw events in the `send_input` shape. A gesture
  on a locator lands at the center of the part of the node that is
  visible (clipped by scrollers and the window; a span in its glyphs),
  throws saying why when no part is, and never scrolls. It lands on the
  node or throws, never elsewhere: the node or something in it must take
  the pointer there, or a container that captures it
  (`pointerEvents="all"`), or the one a `pointerEvents="none"` node lets
  it through to. A tap on a node that something covers at that point
  throws and names the cover; one whose own shape misses its center (a
  path, a ring) throws and names the container that took the pointer. A
  point (`{ x, y }`) lands on whatever is there. Each verb returns after
  the frame its last event landed in, so the tree is current.
- There is no wall clock: time passes only by `app.frame(n)` and
  `app.advance(ms)`, timers fire with the frame their time falls in,
  `performance.now()` is 0 and the date starts at 2000-01-01 UTC and moves
  with the frames. Nothing waits and nothing is retried. `{ fps: 1000 }`
  as the third argument of `test` makes a frame one millisecond.
- The window is 1280 x 720 at display scale 1 unless the test says
  otherwise: `test(name, fn, { size: [390, 844], scale: 3 })` mounts in a
  390 x 844 window (`windowSize()`, boxes) with 1170 x 2532 pixels
  (`pixels()`, snapshots, `displayScale()`); the next test is back at the
  default. A breakpoint is tested by mounting at the size either side of
  it. Each side times the scale must be whole pixels.
- `{ touch: { tapSlop: 24 }, pointsPerMm: 6 }` stand in for the
  platform's touch tuning (merged over the fallback, `source: "platform"`,
  still under the app's `setTouch`) and the display density (null by
  default).
- `await app.settle()` runs the app until it is at rest: what it started
  (a fetch, a file read, a query) has landed, no timer is due and no frame
  is demanded. Use it after an action that loads or animates, in place of
  a guessed `frame(n)`: a transition is played to its end. A timer due
  later is not waited for (`advance` reaches it). An app that never rests
  (an `onFrame` loop, a looping animation) fails it after 5000 ms of app
  time (`{ maxMs }` for another cap), naming what still wanted frames.
- `await app.link(link)` delivers a link as the OS does (throws when the
  app has no `onLink`); `app.requestedLinks()` lists the links the app asked
  to open with `openLink`, oldest first: under test each is
  recorded, none opened, and the app's call resolves at once.
  `app.requestedShares()` lists what the app handed to `navigator.share`
  (`{ title, text, url, files: [{ path, name, type }] }`, unset fields null):
  under test no sheet shows and the call resolves at once.
  `app.requestedHaptics()` lists the touch feedback calls the app made
  (`{ intent, weight, intensity, at }`, `weight` and `intensity` null but
  for `impact`): under test each is recorded and none plays.
  `app.clipboard()` reads the clipboard (null, `{ text }` or `{ type,
  data }`) and `app.setClipboard(content)` puts a text, an image or null
  on it for the app to paste: under test it is the engine's own
  clipboard, never the OS's.
  `app.setAvailability(name, state)` sets what `availability(name)` reads
  (`"available"`, `"unavailable"` or `"unknown"`); under test link,
  dialog, share, clipboard-image, haptics, wake and notify read
  `"available"`, and so does discovery in a project that declares a service
  type; camera, microphone and audio `"unknown"`, and video-encode the
  platform's own answer (`"unknown"` until `flux:video` loads or a
  `record()` ran). A reader updates with the next
  frame: `settle()` after it.
  `app.setPermission(name, state)` sets what `permission(name)` and
  `Flux.permission(name)` read for `camera`, `microphone`, `exact-wake`,
  `notify` or `alarm` (`"granted"`, `"denied"` or `"prompt"`); a test
  engine reads each as `"granted"` until a
  test sets one. A reader updates with the next frame: `settle()` after
  it.
  `await app.debug(name, args)` calls a command the
  app registered with `registerDebug` and returns its value: the way to
  put a loaded app into a state its UI reaches slowly. An async command
  is awaited, as `until` waits (frames run for its timers). A `gamepad` event
  in `app.input` seats and drives a synthetic pad, as `send_input` does.
- `await app.camera({ width, height, data })` makes an RGBA8 image (a
  `decodeImage` result, or pixels the test builds) what the camera sees:
  every camera the app opens shows it, with no device and no prompt, and
  an open one shows it from the next frame. Call it before the app opens
  its camera; call it again to show another image. A QR code in it is
  decoded as from a real camera, so `settle()` after the open and read
  the app's barcode state.
  The scanner runs on real time, not on the test's frames: it decodes
  about three frames a second and reports a payload at most once a
  second. A still installed into an open camera within a third of a
  second of a decode is passed over with no decode, and a payload within
  a second of the last report is dropped, even a different one; no
  `frame(n)`, `advance(ms)` or `settle()` changes that. To read a second
  code, install it and open a new camera (mount the scanner again): each
  open starts its own scanner, which decodes the image it opens on.
- `app.dialog(answer)` answers the app's next file dialog (`flux:dialog`):
  `{ files: [path, ...] }`, `{ directory: path }` or `{ cancel: true }`; no
  dialog is shown and the app's call resolves to handles on the paths (an
  empty list or null on a cancel). It resolves once the app took the
  answer, to the request the app made: keep the promise, drive the app,
  then await it to assert the kind and options the app asked with.
- `await app.microphone({ sampleRate, samples })` makes a mono float clip
  what the microphone hears: every microphone the app opens at that rate
  holds it from the open, with no device and no prompt (`settle()` after
  the mount, the open resolves through the engine), and an open one hears it now
  (a runtime module reading the session included). Call it before the
  app opens its microphone; call it again to say more. An open at another
  rate fails naming both rates.
- Past a node's record: `locator.outline()` is the subtree as an outline
  (kind, label, text, box per line, no ids) to pin a layout or print it;
  `locator.pixel(x, y)` is `[r, g, b, a]` at a point of the node and
  `locator.pixels()` the whole image, drawn now with no time passing (the
  last resort, for what only the picture shows); `await
  app.painted(locator)` runs one frame and returns what its paint drew of
  the node, the capture riding the frame - the probe for a write made in
  a frame being in that frame, where `pixels()` paints afresh after the
  fact; `app.gpu({ label })` is the GPU inventory `/gpu` reports, where
  "does it draw" is a count, and `app.stats({ windowFrames })` the
  statistics `/stats` reports (the residency gate's `regions*`, the
  pools' `app.poolHits`/`poolMisses`, what the app registered with
  `registerStat`), where "did it stream" is a count too.
- The data folder and the fetch cache are empty at the start of every
  test, and no gamepad is seated.
- A failure prints the app time and frame, what still demanded frames,
  the whole outline and a snapshot's path under `.solidrt-data/test/`
  beside the error: read them before changing the test. The method (what to test at
  which layer, when to `settle`) is @solidrt/cli agents/testing.md.
