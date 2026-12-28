# sol test

{{ usage test }}

This command runs the tests of a project on the runtime that the code ships
on, and not on Bun. Thus, a test that passes here also passes where the code
runs.

The command bundles each test file. The imports of the file select the binary
that runs it:

| Test file | Binary |
| --- | --- |
| a flux test: the file, and the modules that it imports, do not use the app runtime | the `flux` binary |
| an app test: the file, or a module that it imports, uses the app runtime | the dev client, without a window |

Every test runs in its own engine.

```sh
sol test                       # every tests/*.test.ts under the current folder
sol test packages/router       # the same, under that folder
sol test tests/route.test.ts   # one file
sol test tests/a.test.ts tests/b.test.ts   # several files or folders, each once
sol test tests/counter.test.tsx  # an app test, on the dev client
sol test --filter matchPath    # only the tests whose name contains the text
sol test --seed 12345          # the same tests on another Math.random sequence
sol test --only app            # one layer: the app tests (or `flux`)
sol test --durations           # every test with the time it took
```

## Options

{{ options test }}

| Option | Description |
| --- | --- |
| `--filter <text>` | Runs only the tests with this text in their name. |
| `--only <flux\|app>` | Runs only the flux tests or only the app tests. |
| `--seed <n>` | Gives `Math.random()` a different sequence. The default is 0. |
| `--durations` | Lists the time of every test. |
| `-- <args...>` | Everything after `--` goes to the test files as their arguments. |

## Write a test

Put a test file in the `tests/` folder of its package or project, never next to
the source files. Its name is `<something>.test.ts` or `<something>.test.tsx`.

A test of plain logic or of a flux program uses `flux:test`:

```ts
import { test, expect } from "flux:test"
import { matchPath } from "../src/route.ts"

test("matchPath: a param segment matches any value", () => {
  expect(matchPath("/users/$id", "/users/7")).toEqual({ id: "7" })
})
```

Tests have no groups. There is no `describe`, and there are no hooks:

- The file is the group.
- The name of a test is a sentence that names its subject.
- Shared setup is a plain function that a test calls.
- To run only some of the tests, use `--filter`.

The [Runtime reference](/runtime/modules/) lists the matchers with the module.

A flux test runs in real time. Its timers, `performance.now()` and
`Date.now()` use the real clock. To test logic with a timeout, wait for the
timeout. As an alternative, make the delay a parameter, so that the test can
give a short one.

## How a file runs

Each file runs in a new process. The files run one after the other.

**The working folder** is a sandbox in `.solidrt-data/` of the package or
project that contains the `tests/` folder. The command empties it before every
test. Thus, a test can write to relative paths, and no test starts with stored
data.

Each run has a folder of its own, `.solidrt-data/test-<pid>/`. Thus, you can do
two runs of the same project at the same time. The next run removes the folders
of the runs that are completed.

**The files of the project** are available as they are for an app:

- A path below `assets/` reads the `assets/` folder of the project. This folder
  is read-only.
- An import `with { type: "binary" }` puts the file in the bundle as a
  `Uint8Array`.
- An import `with { type: "text" }` puts the file in the bundle as a string.

**The code of the file** runs one time to list the tests, and one more time for
each test, in a new engine. Thus, a test starts from the initial state of the
file. The next test does not see what a test changed, registered or did not
stop. A test has the same result alone and after other tests.

Because the top level of the file runs again for every test, use it only to
register tests and for fast setup.

## Failures

The command never runs a failed test again. For a failure, it prints this
information, in this order:

1. The expected value, the received value and the source line.
2. What the engine of the test did at that moment. For example,
   `In flight: 1 fetch` names work that the test started and that was not
   complete.
3. What the test printed.

These also make a test fail:

| Problem | Result |
| --- | --- |
| an uncaught error, for example a throw in a timer callback, or a rejection that no code handles | the test in which it occurs fails |
| a test that is not complete after 30 seconds, also in a synchronous loop | the test fails with a timeout |
| a test that waits for a promise that nothing can settle | the test fails immediately |

Thus, a test that never ends cannot pass. The full time of a file has no
limit. If a file completes no test for 120 seconds, the command stops the file
and continues with the next file. If a test fails or a file is stopped, the
exit code of the command is not zero.

The line of a file shows the time of its tests. The last line shows the time of
the full run. `--durations` lists the time of every test. Use it to find a test
that is slow or near the limit.

## Random numbers

`Math.random()` has a fixed seed in the engine of every test. This applies to a
test that uses random input, and to the code under test. Thus, they do the same
in every run, and the tests before them have no effect.

`--seed <n>` runs the tests with a different sequence, to try more input. If
you find a failure in this way, the same number gives the same failure again:

```sh
sol test tests/pick.test.ts --seed 12345
```

## Arguments, isolates and assets

The test file gets everything after `--` as its `flux:process` argv.

An app test runs with the isolates of the project. The command finds the
`"use isolate"` modules in the source folder. This is the folder of the entry:
`src/`, or a different folder if `solidrt.entry` names one. The modules have
the same names as in `sol run`. Thus, `isolate("mesher")` works from the loaded
app and from the test. A package without an app entry has no isolates of its
own.

An app test reads `assets/` as the app does with the dev server. The files are
the output of [sol assets](../assets/docs.md) for the dev profile: a converted
file has the path of its source. A flux test reads the `assets/` folder of the
project as it is.

A test can import every module that does not need a window, for example
`flux:fs`, `flux:http` and `flux:sqlite`. To test a server, start it with
`serve` and call it with `fetch` over loopback.

## Wait for work

A test can start work and have no promise for it. Wait for that work with
`settle()`, not with a delay:

```ts
import { test, expect, settle } from "flux:test"

test("save writes the record", async () => {
  save(record) // writes in the background
  await settle()
  expect(await file(path).text()).toBe(expected)
})
```

`settle()` ends when nothing that the test started is still in flight. This is
work that completes by itself:

- A fetch.
- A read of a body or a file.
- A query.
- A connection that opens.
- A call to an isolate.

The work is complete, and the code that waited for it ran. `settle()` does not
wait for things that stay: a server that listens, an open socket, a child
process that runs, or a timer.

## App tests

A test that imports `@solidrt/test` is an app test. It runs on the dev client
without a window. It does not use the real time. Its time is the frames that
the test asks for:

```ts
import { test, expect } from "@solidrt/test"

test("the hint shows after half a second", async app => {
  let shown = false
  setTimeout(() => (shown = true), 500)
  await app.advance(499)
  expect(shown).toBe(false)
  await app.frame()
  expect(shown).toBe(true)
}, { fps: 1000 })
```

To test a user interface, mount it. Find the nodes by what a user sees. Send
input, which goes through the same path as real input:

```tsx nocheck
import { test, expect } from "@solidrt/test"

test("a tap increments", async app => {
  let counter = await app.mount(() => <Counter />)
  await app.tap(counter.find({ text: "Increment" }))
  expect(counter.find({ text: "1" }).visible).toBe(true)
})
```

### Mount and find

| Call | What it does |
| --- | --- |
| `app.mount(ui)` | mounts a user interface. It takes what `render` takes, and returns a locator for the window. |
| `app.load(() => import("../src/index.tsx"))` | starts a full entry |
| `find({ text })`, `find({ label })`, `find({ kind })` | finds a node by its text, by its `label` prop or by its kind. A string must match exactly. A RegExp can match a part. |
| `app.ref()` | returns a locator that is also a ref |

A locator finds its node again each time you use it. It names one node. These
properties read the node as the `/tree` endpoint of the control API reports it:
`text`, `box`, `props`, `visible` and `record`. If no node matches, the error
lists the texts and the labels that are there.

### Send input

`app.tap`, `app.drag`, `app.key`, `app.type` and `app.input` send input. The
events have the same form as the events of the MCP tool `send_input`.

A tap on a locator goes to the center of the visible part of the node. It does
not scroll the node into view. The tap fails in these cases, and the error
gives the cause:

- No part of the node is visible.
- Something covers the node at that point. The error names the cover.
- The node does not get the pointer at that point. For example, the center of a
  ring is not part of its shape.

`app.drag` uses the same rules for its two ends. A tap on a point
(`{ x, y }`) goes to the element that is there.

The data folder and the fetch cache are empty at the start of every test.

### Time

| Call | What it does |
| --- | --- |
| `app.frame(n)` | runs `n` frames |
| `app.advance(ms)` | runs the number of frames that covers this time |
| `app.time` | the app time until now |

Nothing runs between two frames. A timer fires with the frame that its time
falls in. Thus, the frame is the smallest unit of time in a test. At the
default of 60 fps, it is 16.7 ms. If a test must check a limit to the
millisecond, set `{ fps: 1000 }`.

`performance.now()` returns 0. The calendar starts at 2000-01-01T00:00:00Z, in
UTC, and moves with the frames. Every test starts at time 0 in its own engine,
as a flux test does.

### The window

The window is 1280 x 720 at display scale 1. A test can set its own size:

```tsx nocheck
test("the sidebar collapses on a phone", async app => {
  let root = await app.load(() => import("../src/index.tsx"))
  expect(root.find({ label: "sidebar" }).exists).toBe(false)
}, { size: [390, 844], scale: 3 })
```

| Option | Meaning |
| --- | --- |
| `size` | the size of the window in logical points. `windowSize()` returns it, and the boxes use this unit. |
| `scale` | the display scale. `displayScale()` returns it. |

The window has `size * scale` pixels. `pixels()` returns this size, and a
snapshot has it. Each side multiplied by the scale must be a whole number of
pixels. The next test has the default window again, and the default frame rate.

To test a breakpoint, mount the user interface at a size on each side of it.

### Touch and density

Two more options replace what the platform reports:

| Option | Meaning |
| --- | --- |
| `touch` | the touch settings of the platform, in logical points. The fields that you give replace the default values. `touch()` then has `source: "platform"`. The `setTouch` of the app still has priority. |
| `pointsPerMm` | the density of the display, in logical points per millimetre. `pointsPerMm()` returns it. It is null if the test does not set it. |

Use them to test a gesture on a screen with a large touch slop, or a layout
that uses millimetres:

```tsx nocheck
test("a small drag stays a tap", async app => {
  // ...
}, { touch: { tapSlop: 24, panSlop: 24 }, pointsPerMm: 6 })
```

### Wait until the app is at rest

`app.settle()` runs the app until it is at rest. Use it, and do not guess a
number of frames:

```tsx nocheck
test("the list loads", async app => {
  let root = await app.load(() => import("../src/index.tsx"))
  await app.tap(root.find({ text: "Load" }))
  await app.settle()
  expect(root.find({ label: "rows" }).findAll({ kind: "text" }).length).toBe(20)
})
```

The app is at rest when all of these are true:

- Nothing that the app started is in flight, for example a fetch or a file
  read. This includes glyphs that a text still waits for. No app time passes
  during this wait.
- No timer is due.
- The app demands no frame.

`settle()` runs each frame that the app demands. Thus, a transition runs to its
end, and the test reads the final state. A timer that is already due fires with
the next frame. `settle()` does not wait for a timer that is due later. Use
`app.advance(ms)` for it.

Some apps never come to rest, because of a frame callback that never stops, an
animation that repeats, or a video that plays. For such an app, `settle()`
fails after 5000 ms of app time. `app.settle({ maxMs })` sets a different
limit. The error names what still demanded frames.

`settle()` also waits until the renderer has drawn all frames. This wait has no
limit while the renderer makes progress. If the renderer makes no progress for
5 seconds, `settle()` fails.

### Links, debug commands and gamepads

- `app.link(link)` sends a link to the app, as the OS does.
- `app.debug(name, args)` calls a debug command of the app and returns its
  value. The app registers the command with `registerDebug` from `sol:dev`. Use
  it to put a loaded app into a state that takes many steps in the user
  interface.
- A `gamepad` event in `app.input` controls a simulated gamepad.

### Read what the app shows

If the record of a node is not sufficient, use one of these. Try them in this
order:

| Order | Call | What you get |
| --- | --- | --- |
| 1 | `locator.outline()` | the subtree as text, with one line for each node: its kind, label, text and box, and no ids. Compare a full layout with a string, or print what is there. |
| 2 | `app.gpu({ label })` | the GPU resources, as the `/gpu` endpoint of the control API reports them. To know if something draws, read a count here, not a picture. |
| 3 | `locator.pixel(x, y)` | one pixel of the node, as `[r, g, b, a]` |
| 3 | `locator.pixels()` | the image of the node |

`pixel` and `pixels` draw the node immediately from the current tree. They run
no frame, and no time passes. Thus, they show a transition at its current
position. Use pixels last, only for what you can see in no other way.

### When an app test fails

The report shows what the test saw:

- The app time and the frame of the failure.
- What still demanded frames, for example a transition on a named node, or a
  frame callback.
- The full app, as `outline()` prints it.
- The path of a snapshot of the frame. The file is in `.solidrt-data/test/` of
  the project.

```
  FAILED: a tap increments
    AssertionError: expect(received).toBe(expected)
    Expected: true
    Received: false
        at <anonymous> (tests/counter.test.tsx:7:52)
    At: 33.33 ms of app time, frame 2
    Frames demanded by: a transition on view labelled "count"
    Outline:
      window 0,0 1280x720
        view [count] 20,20 200x40
          text "0" 20,20 200x40
    Snapshot: .solidrt-data/test/counter/failures/a-tap-increments.png
```

## Flux test or app test

A file is an app test when it, or a module that it imports, uses the app
runtime. This is a `sol:` module, a `runtime:` module, or a module of the
rendering layer, for example `flux:rendertree`. A `.test.tsx` file is always
an app test. A test that imports a `.tsx` file is also an app test.

The command puts the bundle of an app test, and a data folder for that file, in
the folder of the run, `.solidrt-data/test-<pid>/` of the project.

`--only flux` and `--only app` run one type of test. Use them on a computer
that has only one of the two binaries.

## More

The testing guide of `@solidrt/cli` (`agents/testing.md`) gives the method. It
tells you what to test, and with which type of test. It also tells you how to
name a test, how time works, and how to read a failure.

`sol check` also checks the types of the test files.
