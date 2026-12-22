// The list of tests/data/test262-intl402/expected-failures.json, checked
// from the data's side: every listed file is in the vendored subset and
// runs (its features are run), and every listed feature is one a vendored
// file names. That a listed file fails, and an unlisted one passes, the
// intl402-*.test.ts files check.
import { expect, test } from "flux:test"
import INTL from "./data/test262-intl402/intl.json"
import DATETIMEFORMAT from "./data/test262-intl402/datetimeformat.json"
import { expected, skippedFeature, type Case } from "./common/test262"

let cases = [INTL, DATETIMEFORMAT].flat() as Case[]

test("every listed file is vendored and run", () => {
  let run = new Set(cases.filter((c) => skippedFeature(c) === undefined).map((c) => c.path))
  let stale = Object.keys(expected.files).filter((path) => !run.has(path))
  expect(stale).toEqual([])
})

test("every listed feature is named by a vendored file", () => {
  let named = new Set(cases.flatMap((c) => c.features))
  let stale = Object.keys(expected.features).filter((feature) => !named.has(feature))
  expect(stale).toEqual([])
})
