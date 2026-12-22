// The test262 runner the intl402-*.test.ts files share: one test() per
// test262 file, so each runs in an engine of its own, as harness plus
// source through indirect eval (no file of the subset is a module, async,
// strict-only or negative test). expected-failures.json names what is not
// run (`features`, each with its reason) and the files that fail (`files`,
// each with its reason); a listed file that passes fails its test, so the
// list stays true (checked from both sides in intl402-list.test.ts too).
import { test } from "flux:test"
import { platform } from "flux:process"
import HARNESS from "../data/test262-intl402/harness.json"
import EXPECTED from "../data/test262-intl402/expected-failures.json"

export type Case = {
  path: string
  includes: string[]
  features: string[]
  flags: string[]
  source: string
}

export type Expected = {
  features: Record<string, string>
  files: Record<string, string>
}

// The harness files every test262 test runs with.
const DEFAULT_HARNESS = ["assert.js", "sta.js"]

let harness = HARNESS as Record<string, string>
export let expected = EXPECTED as Expected

// The error a test262 file throws, as text; null when it passes.
function failure(c: Case): string | null {
  let names = [...DEFAULT_HARNESS, ...c.includes]
  let source = names.map((name) => harness[name]).join("\n") + "\n" + c.source
  try {
    ;(0, eval)(source)
    return null
  } catch (error: any) {
    let name = error?.constructor?.name ?? typeof error
    return `${name}: ${error?.message ?? String(error)}`
  }
}

// The feature of `c` that is not run, if any.
export function skippedFeature(c: Case): string | undefined {
  return c.features.find((feature) => feature in expected.features)
}

// One test() per file of `cases` whose features are run.
// A file that builds or reads local time with Date (`new Date(y, m, d)`,
// `getHours()`) and formats it in the default zone. On Windows the
// engine's Date takes the offset of the present moment for every date
// (okf/upstream/quickjs-ng-windows-date-offset-ignores-the-date.md) and
// reads no TZ, so on a machine with daylight saving such a file compares
// two different local times; it is not run there.
const LOCAL_TIME =
  /\bnew Date\(\s*-?\d+\s*,|\.get(?:Hours|Minutes|Seconds|Date|Day|Month|FullYear|TimezoneOffset)\(/

export function runGroup(cases: Case[]) {
  for (let c of cases) {
    if (skippedFeature(c) !== undefined) continue
    if (platform === "win32" && LOCAL_TIME.test(c.source)) continue
    let reason = expected.files[c.path]
    test(c.path, () => {
      let error = failure(c)
      if (reason === undefined && error !== null) throw new Error(error)
      if (reason !== undefined && error === null) {
        throw new Error(
          `Listed as failing (${reason}) but passes: take it out of expected-failures.json`,
        )
      }
    })
  }
}
