// A flux tool of the asset stage's tests: the source's characters in
// reverse order. It reads the source first, then waits `waitMs` (a slow
// tool), so a test can change the source while it runs. `poke` appends a
// line to the file it names once the output is written (a tool that
// changes another conversion's source). `next` writes the next source of a
// chain once the output is written: the source's path with its number one
// higher (`g1.rev` writes `g2.rev`, a tool that writes a new source on
// every run). `holdWhile` holds the run after it read while a file at the
// path it names exists, HOLD_LIMIT_MS at most (a conversion the test lets
// end). A source that
// reads "fail" fails the conversion, its message printed with
// console.error, which the flux binary prints on stderr. `warn` prints its
// text with console.warn (on stderr too) on a run that succeeds. It prints
// "run" and its pid on every run, and "read" once it read the source, which
// the tests count and look for.

import { file } from "flux:fs"
import { argv, exit, pid } from "flux:process"
import { checkConvertOptions, convertRequest, convertRequestPath } from "@solidrt/core/convert"

/** How long `holdWhile` holds a run at most: a test's own bound. */
const HOLD_LIMIT_MS = 30000
/** How often a held run looks whether its file is gone. */
const HOLD_POLL_MS = 25

let requestPath = convertRequestPath(argv)
if (requestPath === undefined) {
  console.error("Usage: rev.flux.ts --convert <request file>")
  exit(1)
}
let request = convertRequest(await file(requestPath).json())
checkConvertOptions(request.options, ["waitMs", "holdWhile", "poke", "warn", "next"])
console.log("run")
console.log(`pid ${pid}`)
let text = await file(request.source).text()
console.log("read")
let wait = request.options.waitMs
if (typeof wait === "number") await new Promise<void>((resolve) => setTimeout(resolve, wait))
let hold = request.options.holdWhile
if (typeof hold === "string") {
  let end = Date.now() + HOLD_LIMIT_MS
  while (Date.now() < end && (await file(hold).exists())) await new Promise<void>((resolve) => setTimeout(resolve, HOLD_POLL_MS))
}
if (text.trim() === "fail") {
  console.error(`rev: ${request.source} fails on purpose`)
  exit(1)
}
await file(request.output).write([...text.trimEnd()].reverse().join("") + "\n")
let poke = request.options.poke
if (typeof poke === "string") await file(poke).write(`${await file(poke).text()}poke\n`)
let chained = request.options.next === true ? /^(.*?)([0-9]+)(\.rev)$/.exec(request.source) : null
if (chained !== null) {
  let number = Number(chained[2]) + 1
  await file(`${chained[1]}${number}${chained[3]}`).write(`${number}\n`)
}
let warn = request.options.warn
if (typeof warn === "string") console.warn(warn)
await file(request.result).write(JSON.stringify({ inputs: [], consumed: [], cache: [] }))
