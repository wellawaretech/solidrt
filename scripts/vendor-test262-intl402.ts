#!/usr/bin/env bun

// Vendors the test262 intl402 subset the flux Intl runs (the Intl object
// and DateTimeFormat, what this build ships) into
// flux/tests/data/test262-intl402/: one JSON per group of the test files
// with their front matter, and one of the harness files they include.
// It reads a local test262 checkout and downloads nothing.
//
//   bun scripts/vendor-test262-intl402.ts <test262 checkout>
//
// Then update the commit in the README there and bring
// expected-failures.json in line with what the intl402-*.test.ts files
// report.

import { spawnSync } from "node:child_process"
import {
  copyFileSync,
  existsSync,
  readdirSync,
  readFileSync,
  statSync,
  writeFileSync,
} from "node:fs"
import { dirname, join, relative, resolve } from "node:path"
import { fileURLToPath } from "node:url"

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..")
const OUT = join(ROOT, "flux/tests/data/test262-intl402")

// The groups and the intl402 directories each holds. The top-level files
// of intl402 go with the Intl object's own tests.
const GROUPS: Record<string, string[]> = {
  intl: ["Intl", "."],
  datetimeformat: ["DateTimeFormat"],
}
// The harness files every test runs with.
const DEFAULT_HARNESS = ["assert.js", "sta.js"]
// The highest ASCII code point: the files written are ASCII only.
const ASCII_MAX = 0x7f
// The width of a \u escape's hex digits.
const ESCAPE_DIGITS = 4

type Case = {
  path: string
  includes: string[]
  features: string[]
  flags: string[]
  source: string
}

// A list key of the YAML front matter: inline (`[a, b]`) or a block of
// `- a` lines.
function frontMatterList(frontMatter: string, key: string): string[] {
  let lines = frontMatter.split("\n")
  for (let i = 0; i < lines.length; i++) {
    let match = new RegExp(`^${key}:\\s*(.*)$`).exec(lines[i])
    if (!match) continue
    let rest = match[1].trim()
    if (rest.startsWith("[")) {
      return rest
        .replace(/^\[|\]$/g, "")
        .split(",")
        .map((item) => item.trim())
        .filter((item) => item !== "")
    }
    let items: string[] = []
    for (let j = i + 1; j < lines.length && /^\s+-\s/.test(lines[j]); j++) {
      items.push(lines[j].replace(/^\s+-\s+/, "").trim())
    }
    return items
  }
  return []
}

function testFiles(dir: string): string[] {
  let files: string[] = []
  for (let name of readdirSync(dir).sort()) {
    let path = join(dir, name)
    if (statSync(path).isDirectory()) files.push(...testFiles(path))
    else if (name.endsWith(".js") && !name.includes("_FIXTURE")) files.push(path)
  }
  return files
}

// JSON with every character past ASCII as a \u escape.
function asciiJson(value: unknown): string {
  return (
    JSON.stringify(value, null, 1).replace(/[^\x00-\x7f]/g, (c) => {
      return `\\u${c.charCodeAt(0).toString(16).padStart(ESCAPE_DIGITS, "0")}`
    }) + "\n"
  )
}

let checkout = process.argv[2]
if (!checkout || !existsSync(join(checkout, "test/intl402"))) {
  console.error("Usage: bun scripts/vendor-test262-intl402.ts <test262 checkout>")
  process.exit(2)
}
let intl402 = join(checkout, "test/intl402")
let commit = spawnSync("git", ["rev-parse", "HEAD"], {
  cwd: checkout,
  encoding: "utf8",
}).stdout.trim()

let harnessNames = new Set(DEFAULT_HARNESS)
for (let [group, dirs] of Object.entries(GROUPS)) {
  let cases: Case[] = []
  for (let dir of dirs) {
    let files =
      dir === "."
        ? readdirSync(intl402)
            .filter((name) => name.endsWith(".js"))
            .sort()
            .map((name) => join(intl402, name))
        : testFiles(join(intl402, dir))
    for (let file of files) {
      let source = readFileSync(file, "utf8")
      let frontMatter = /\/\*---([\s\S]*?)---\*\//.exec(source)?.[1] ?? ""
      let includes = frontMatterList(frontMatter, "includes")
      includes.forEach((name) => harnessNames.add(name))
      cases.push({
        path: relative(intl402, file),
        includes,
        features: frontMatterList(frontMatter, "features"),
        flags: frontMatterList(frontMatter, "flags"),
        source,
      })
    }
  }
  writeFileSync(join(OUT, `${group}.json`), asciiJson(cases))
  console.log(`${group}: ${cases.length} files`)
}

// The one change to the harness: testWithIntlConstructors (testIntl.js)
// runs its function on Intl.Collator and Intl.NumberFormat first,
// unconditionally, and flux leaves both out; without the change every file
// that uses it fails on them before it reaches DateTimeFormat. The
// runtime's left-out constructors are taken out of that list.
const HARNESS_PATCHES: Record<string, [string, string]> = {
  "testIntl.js": [
    'var constructors = ["Collator", "NumberFormat", "DateTimeFormat"];',
    'var constructors = ["DateTimeFormat"]; // flux: the other constructors are left out',
  ],
}

let harness: Record<string, string> = {}
for (let name of [...harnessNames].sort()) {
  let source = readFileSync(join(checkout, "harness", name), "utf8")
  let patch = HARNESS_PATCHES[name]
  if (patch) {
    if (!source.includes(patch[0])) {
      console.error(`The harness patch of ${name} no longer applies: look at the new harness`)
      process.exit(1)
    }
    source = source.replace(patch[0], patch[1])
  }
  harness[name] = source
}
writeFileSync(join(OUT, "harness.json"), asciiJson(harness))
copyFileSync(join(checkout, "LICENSE"), join(OUT, "LICENSE"))
for (let name of readdirSync(OUT)) {
  if (readFileSync(join(OUT, name)).some((byte) => byte > ASCII_MAX)) {
    console.error(`Not ASCII: ${name}`)
    process.exit(1)
  }
}
console.log(`Harness: ${Object.keys(harness).join(", ")}`)
console.log(`Commit: ${commit}`)
