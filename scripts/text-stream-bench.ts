// Drives packages/core/examples/text-stream.tsx over the control API and
// prints what streamed text costs: one long <text> ("one") against one
// <text> per paragraph ("blocks").
//
// Usage: bun scripts/text-stream-bench.ts <command> <port> <clientId> [options]
//
//   append [sizes] [appends]  per append frame, the worst frame of each:
//                             median / max of the layout and paint figures,
//                             modes one and blocks, text in view and out.
//                             MODES, VIEWS and WRAP (env) narrow the cells.
//   timer                     the 10 s timer run at 1 000 words, both modes.
//   rest [sizes]              the text in view at rest, an unrelated repaint
//                             every frame, 4 s per size.
//   sweep [words] [px] [frames]  scroll through the text, px a frame.
//   picture [dir] [refDir]    (a) the text after 20 appends against a fresh
//                             mount of the same string; (b) raw snapshots of
//                             the viewport at ten offsets through the
//                             16 000-word text, written to dir and, with
//                             refDir, compared byte for byte with the files
//                             there (a run on another build).
//
// Start the app first:
//   bun run sol run packages/core/examples/text-stream.tsx --project --port <N>
// and take the client id from /clients. Mute user input while measuring.

let [command, port, client, ...rest] = process.argv.slice(2)
if (!command || !port || !client) {
  console.error(
    "Usage: bun scripts/text-stream-bench.ts <append|timer|rest|sweep|picture> <port> <clientId> [...]",
  )
  process.exit(1)
}

// Retries of a control request the server answers with "busy" or "timed out".
const RETRIES = 5
// Longest wait for a debug command or a settle, ms.
const WAIT_MS = 30000
// Appends per measured cell, after one warm-up append.
const APPENDS = 20
// Words per append.
const APPEND_WORDS = 3
// Words of the timer run and of the picture check (a).
const TIMER_WORDS = 1000
// Length of the timer run, ms.
const TIMER_MS = 10000
// Warm-up and window of a rest run, ms.
const REST_WARM_MS = 2000
const REST_MS = 4000
// The sweep's text, scroll step per frame (px) and frame count.
const SWEEP_WORDS = 16000
const SWEEP_PX = 8
const SWEEP_FRAMES = 600
// Picture check (b): the text and the number of offsets through it.
const PICTURE_WORDS = 16000
const PICTURE_OFFSETS = 10
// Height of the picture check's crop at the end of the text, px.
const CROP_HEIGHT = 600
// Width of the example's text column, px.
const COLUMN_WIDTH = 400

let base = `http://127.0.0.1:${port}/__control__`
let url = (path: string) => `${base}${path}${path.includes("?") ? "&" : "?"}client=${client}`

let get = async (path: string) => {
  for (let i = 0; i < RETRIES; i++) {
    let r = await fetch(url(path))
    if (r.status === 503 || r.status === 504) continue
    return r.json()
  }
  throw new Error(`Timed out: ${path}`)
}
let debug = async (name: string, args: unknown = {}) =>
  (
    await fetch(url(`/debug?name=${name}&max=${WAIT_MS}`), {
      method: "POST",
      body: JSON.stringify(args),
    })
  ).json()
let settle = async () => {
  let s = await get(`/settle?max=${WAIT_MS}`)
  if (!s.settled) console.error("Not settled:", JSON.stringify(s))
}
let wait = (ms: number) => new Promise((r) => setTimeout(r, ms))
let pick = (o: any, keys: string[]) => Object.fromEntries(keys.map((k) => [k, o?.[k]]))
let median = (a: number[]) => {
  let s = a.slice().sort((x, y) => x - y)
  let m = s.length >> 1
  return s.length % 2 ? s[m]! : (s[m - 1]! + s[m]!) / 2
}
let round = (n: number) => Math.round(n * 100) / 100

// The figures of one frame's record (`window.worst`) per append; a field the
// build does not report reads as "-".
let FIELDS: [string, (w: any) => number | undefined][] = [
  ["layoutMs", (w) => w.layoutMs],
  ["paintMs", (w) => w.paintMs],
  ["jsMs", (w) => w.jsMs],
  ["measureCalls", (w) => w.measureCalls],
  ["wordHits", (w) => w.wordHits],
  ["wordShapes", (w) => w.wordShapes],
  ["cacheGets", (w) => w.cacheGets],
  ["cacheHits", (w) => w.cacheHits],
  ["dirtiedNodes", (w) => w.dirtiedNodes],
  ["textRasters", (w) => w.paintOps?.textRasters],
  ["linesBroken", (w) => w.linesBroken],
  ["glyphsPlaced", (w) => w.paintOps?.glyphsPlaced],
  ["draws", (w) => w.paintOps?.draws],
]

let append = async (sizesArg?: string, appendsArg?: string) => {
  let sizes = (sizesArg ?? "1000,4000,16000").split(",").map(Number)
  let appends = Number(appendsArg ?? APPENDS)
  await debug("auto", { on: false })
  await debug("follow", { on: false })
  await debug("wrap", { value: process.env.WRAP ?? "wrap" })
  let rows: string[] = []
  for (let mode of (process.env.MODES ?? "one,blocks").split(",")) {
    await debug("mode", { value: mode })
    for (let n of sizes) {
      for (let view of (process.env.VIEWS ?? "in,out").split(",")) {
        await debug("seed", { words: n })
        await settle()
        let st = await debug("state")
        await debug("scrollTo", { y: view === "in" ? st.value.range.y : 0 })
        await settle()
        // Warm: one append not counted.
        await debug("append", { n: APPEND_WORDS })
        await settle()
        let samples: (number | undefined)[][] = FIELDS.map(() => [])
        let frames: number[] = []
        for (let i = 0; i < appends; i++) {
          await debug("append", { n: APPEND_WORDS })
          await settle()
          let s = await get(`/stats?frames=1`)
          let w = s.window?.worst
          if (!w) {
            console.error("No worst frame:", JSON.stringify(s.window))
            continue
          }
          frames.push(w.frame)
          FIELDS.forEach(([, read], f) => samples[f]!.push(read(w)))
        }
        let steps = [...new Set(frames.slice(1).map((f, i) => f - frames[i]!))]
        let cells = samples.map((values) => {
          let known = values.filter((v): v is number => typeof v === "number")
          return known.length ? `${round(median(known))} / ${round(Math.max(...known))}` : "-"
        })
        let line = `| ${mode} | ${n} | ${view} | ${cells.join(" | ")} | ${steps.join(",")} |`
        console.error(line)
        rows.push(line)
      }
    }
  }
  console.log(
    "| mode | words | view | " + FIELDS.map(([name]) => name).join(" | ") + " | frame step |",
  )
  console.log("|" + "---|".repeat(FIELDS.length + 4))
  for (let r of rows) console.log(r)
}

let timer = async () => {
  for (let mode of ["one", "blocks"]) {
    await debug("mode", { value: mode })
    await debug("seed", { words: TIMER_WORDS })
    await debug("follow", { on: true })
    await settle()
    await debug("auto", { on: true })
    await wait(TIMER_MS)
    let s = await get(`/stats?window=${TIMER_MS}`)
    await debug("auto", { on: false })
    await settle()
    let figures = pick(s.window, [
      "frames",
      "p50Ms",
      "p95Ms",
      "maxMs",
      "slowFrames",
      "missedPresents",
    ])
    console.log("timer", mode, JSON.stringify(figures))
  }
}

// The figures of a window of frames at rest or in a sweep.
let restFigures = (s: any) => {
  let w = s.window
  return {
    frames: w.frames,
    p50Ms: w.p50Ms,
    worstPaintMs: w.worst?.paintMs,
    instances: w.rendererInstancesPerFrame,
    drawCalls: w.rendererDrawCallsPerFrame,
    missedPresents: w.missedPresents,
    cadenceHold: s.cadenceHold,
    frameWorkMeanMs: s.frameWorkMeanMs,
  }
}

let restCommand = async (sizesArg?: string) => {
  await debug("auto", { on: false })
  await debug("mode", { value: "one" })
  for (let n of (sizesArg ?? "1000,4000,16000").split(",").map(Number)) {
    await debug("seed", { words: n })
    await debug("follow", { on: true })
    await settle()
    await debug("pulse", { on: true })
    await wait(REST_WARM_MS)
    await wait(REST_MS)
    let s = await get(`/stats?window=${REST_MS}`)
    await debug("pulse", { on: false })
    await settle()
    console.log("rest", n, JSON.stringify(restFigures(s)))
  }
}

let sweep = async (wordsArg?: string, pxArg?: string, framesArg?: string) => {
  let px = Number(pxArg ?? SWEEP_PX)
  let frames = Number(framesArg ?? SWEEP_FRAMES)
  await debug("auto", { on: false })
  await debug("mode", { value: "one" })
  await debug("seed", { words: Number(wordsArg ?? SWEEP_WORDS) })
  await debug("follow", { on: false })
  await settle()
  // From the top of the text: the header is taller than the viewport.
  let st = await debug("state")
  await debug("scrollTo", { y: st.value.textTop })
  await settle()
  let start = Date.now()
  await debug("sweep", { px, frames })
  await settle()
  let span = Date.now() - start
  let s = await get(`/stats?window=${span}`)
  console.log("sweep", px, frames, JSON.stringify(restFigures(s)))
}

let raw = async (node: number, y: number, width: number, height: number) => {
  let s = await get(`/snapshot?node=${node}&x=0&y=${y}&width=${width}&height=${height}&format=raw`)
  return Buffer.from(s.rgbaBase64, "base64")
}
let differing = (a: Buffer, b: Buffer) => {
  let diff = Math.abs(a.length - b.length)
  for (let i = 0; i < Math.min(a.length, b.length); i++) if (a[i] !== b[i]) diff++
  return diff
}

let picture = async (dir?: string, refDir?: string) => {
  await debug("auto", { on: false })
  await debug("mode", { value: "one" })
  await debug("follow", { on: true })
  // (a) Appended against fresh: the end of the text after 20 appends, then
  // the same string mounted anew (a round trip through the other mode).
  await debug("seed", { words: TIMER_WORDS })
  await settle()
  for (let i = 0; i < APPENDS; i++) {
    await debug("append", { n: APPEND_WORDS })
    await settle()
  }
  let snapEnd = async () => {
    let node = (await get("/tree?query=stream")).matches[0]
    let y = Math.max(0, node.height - CROP_HEIGHT)
    return { node, bytes: await raw(node.id, y, COLUMN_WIDTH, CROP_HEIGHT) }
  }
  let appended = await snapEnd()
  await debug("mode", { value: "blocks" })
  await settle()
  await debug("mode", { value: "one" })
  await settle()
  let fresh = await snapEnd()
  console.log(
    "picture appended",
    JSON.stringify({
      heights: [appended.node.height, fresh.node.height],
      bytes: appended.bytes.length,
      differing: differing(appended.bytes, fresh.bytes),
    }),
  )
  // (b) The viewport at offsets through the long text.
  await debug("follow", { on: false })
  await debug("seed", { words: PICTURE_WORDS })
  await settle()
  let st = await debug("state")
  let range = st.value.range.y
  let target = (await get("/tree?query=viewport")).matches[0].id
  let total = 0
  for (let i = 0; i < PICTURE_OFFSETS; i++) {
    let y = Math.round((range * i) / (PICTURE_OFFSETS - 1))
    await debug("scrollTo", { y })
    await settle()
    let s = await get(`/snapshot?node=${target}&format=raw`)
    let bytes = Buffer.from(s.rgbaBase64, "base64")
    if (dir) await Bun.write(`${dir}/offset-${i}.rgba`, bytes)
    if (refDir) {
      let ref = Buffer.from(await Bun.file(`${refDir}/offset-${i}.rgba`).arrayBuffer())
      let diff = differing(bytes, ref)
      total += diff
      console.log("picture offset", i, y, "differing", diff)
    }
  }
  if (refDir) console.log("picture offsets differing total", total)
}

switch (command) {
  case "append":
    await append(rest[0], rest[1])
    break
  case "timer":
    await timer()
    break
  case "rest":
    await restCommand(rest[0])
    break
  case "sweep":
    await sweep(rest[0], rest[1], rest[2])
    break
  case "picture":
    await picture(rest[0], rest[1])
    break
  default:
    console.error(`Unknown command: ${command}`)
    process.exit(1)
}
