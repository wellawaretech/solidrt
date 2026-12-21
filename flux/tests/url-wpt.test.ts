// URL against the web-platform-tests data (tests/data/wpt-url/, its README
// names the commit): every constructor case (a failure, or the href and
// each component) and every setter case. The cases the url crate parses
// differently from the standard are listed in expected-failures.json, and
// the list is checked in both directions: a case outside it that fails is a
// regression, a listed case that passes is a list to update (a bump of the
// url crate shows here what it changed).
import { expect, test } from "flux:test"
import URL_TEST_DATA from "./data/wpt-url/urltestdata.json"
import SETTERS_TEST_DATA from "./data/wpt-url/setters_tests.json"
import EXPECTED_FAILURES from "./data/wpt-url/expected-failures.json"

// A constructor case of urltestdata.json; the strings between them are
// comments.
type ConstructorCase = {
  input: string
  base: string | null
  failure?: boolean
  href?: string
  origin?: string
  protocol?: string
  username?: string
  password?: string
  host?: string
  hostname?: string
  port?: string
  pathname?: string
  search?: string
  searchParams?: string
  hash?: string
}

// A setter case of setters_tests.json: set `attribute` on `new URL(href)`.
type SetterCase = {
  href: string
  new_value: string
  expected: Record<string, string>
}

type ExpectedFailures = {
  constructor: { input: string; base: string | null }[]
  setters: { attribute: string; href: string; new_value: string }[]
}

// The getters a successful constructor case names, in the order WPT checks.
const COMPONENTS = [
  "href",
  "protocol",
  "username",
  "password",
  "host",
  "hostname",
  "port",
  "pathname",
  "search",
  "hash",
  "origin",
] as const

let expectedFailures = EXPECTED_FAILURES as unknown as ExpectedFailures

function constructorKey(input: string, base: string | null): string {
  return JSON.stringify([input, base])
}

function setterKey(attribute: string, href: string, newValue: string): string {
  return JSON.stringify([attribute, href, newValue])
}

// What is wrong with `c`, or null when URL does what the case says.
function constructorProblem(c: ConstructorCase): string | null {
  let base = c.base === null ? undefined : c.base
  if (c.failure) {
    try {
      new URL(c.input, base)
      return "parses, the standard fails it"
    } catch (e) {
      if (!(e instanceof TypeError)) return `throws ${e}, not a TypeError`
    }
    if (URL.canParse(c.input, base)) return "URL.canParse is true"
    if (URL.parse(c.input, base) !== null) return "URL.parse is not null"
    return null
  }
  let url: URL
  try {
    url = new URL(c.input, base)
  } catch (e) {
    return `throws ${e}`
  }
  for (let name of COMPONENTS) {
    let want = c[name]
    if (want !== undefined && url[name] !== want)
      return `${name} is ${JSON.stringify(url[name])}, not ${JSON.stringify(want)}`
  }
  if (c.searchParams !== undefined && url.searchParams.toString() !== c.searchParams) {
    return `searchParams is ${JSON.stringify(url.searchParams.toString())}`
  }
  if (!URL.canParse(c.input, base)) return "URL.canParse is false"
  if (URL.parse(c.input, base)?.href !== url.href) return "URL.parse gives another href"
  return null
}

function setterProblem(attribute: string, c: SetterCase): string | null {
  try {
    let url = new URL(c.href) as unknown as Record<string, string>
    url[attribute] = c.new_value
    for (let [name, want] of Object.entries(c.expected)) {
      if (url[name] !== want)
        return `${name} is ${JSON.stringify(url[name])}, not ${JSON.stringify(want)}`
    }
    return null
  } catch (e) {
    return `throws ${e}`
  }
}

// The failing cases outside `listed`, with what failed, and the listed
// cases that passed.
function compare(failing: Map<string, string>, listed: Set<string>) {
  let unexpected = [...failing]
    .filter(([key]) => !listed.has(key))
    .map(([key, problem]) => `${key}: ${problem}`)
  let fixed = [...listed].filter((key) => !failing.has(key))
  return { unexpected, fixed }
}

test("every constructor case fails only where the list says", () => {
  let failing = new Map<string, string>()
  let count = 0
  for (let c of URL_TEST_DATA as unknown as (string | ConstructorCase)[]) {
    if (typeof c === "string") continue
    count++
    let problem = constructorProblem(c)
    if (problem !== null) failing.set(constructorKey(c.input, c.base), problem)
  }
  expect(count).toBeGreaterThan(0)
  let listed = new Set(expectedFailures.constructor.map((f) => constructorKey(f.input, f.base)))
  expect(compare(failing, listed)).toEqual({ unexpected: [], fixed: [] })
})

test("every setter case fails only where the list says", () => {
  let failing = new Map<string, string>()
  let count = 0
  for (let [attribute, cases] of Object.entries(SETTERS_TEST_DATA)) {
    if (attribute === "comment") continue
    for (let c of cases as unknown as SetterCase[]) {
      count++
      let problem = setterProblem(attribute, c)
      if (problem !== null) failing.set(setterKey(attribute, c.href, c.new_value), problem)
    }
  }
  expect(count).toBeGreaterThan(0)
  let listed = new Set(
    expectedFailures.setters.map((f) => setterKey(f.attribute, f.href, f.new_value)),
  )
  expect(compare(failing, listed)).toEqual({ unexpected: [], fixed: [] })
})
