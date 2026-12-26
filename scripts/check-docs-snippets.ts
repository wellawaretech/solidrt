#!/usr/bin/env bun
//
// The website docs (PAGES below) show the API in fenced `tsx` blocks, and
// nothing else compiles them: a snippet keeps an old signature long after
// the API moved. This stages each page's blocks as one entry under
// .solidrt-data/docs-snippets/ and runs `sol check` on it, so CI fails the
// moment a snippet drifts from the API it shows.
//
// Each block is a module of its own (a page may declare one name in two
// blocks); the page entry imports them all. A relative asset import
// (`./sheet.png`) gets an empty stand-in file, since the check only bundles
// and typechecks. A block that is a fragment by design (free names the
// prose supplies) opts out with `nocheck` on its fence: ```tsx nocheck.
//
// A page can build an app of several files:
//   ```tsx file=src/index.tsx
//     the block is staged at that path of the page's app, so the blocks of
//     the page import each other.
//   ```tsx file=src/books.ts from=examples/reading-list
//     the block is also the whole of that file in the named app, word for
//     word, and the app's sources that other pages show are staged beside
//     it: a guide and the example it builds cannot drift apart. Every source
//     of such an app must be shown by some page.
//   ```tsx file=src/debug.ts with=examples/reading-list
//     the block is a file the reader adds to that app: the app's shown
//     sources are staged beside it, and the app itself does not have it.
//   A page with a file= block that has no from= and no with= builds an app
//   that is complete by itself: nothing is staged beside its blocks.
//   ```tsx file=tests/app.test.tsx from=examples/reading-list part
//     the block is a part of that file: it must occur in it. The parts of
//     a file are joined in page order and checked as that file, so a reader
//     who copies them has all the imports.
// A block can also be the source of the picture below it:
//   ```tsx picture=rect size=320x140
//     scripts/build-docs-pictures.ts makes the picture from the block, and a
//     block that changed after its picture was made fails here.
// Any other word on the fence is an error, as are an empty, an unclosed and
// an indented block: each would pass unchecked. Exits 1 naming each page that fails.

import { cpSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs"
import { dirname, join, relative } from "node:path"
import { fileURLToPath } from "node:url"
import { Glob } from "bun"
import { PAGES, extractBlocks, moduleOf, pictureProblem, type Block } from "./docs-blocks.ts"

let REPO = join(dirname(fileURLToPath(import.meta.url)), "..")
let STAGE = join(REPO, ".solidrt-data", "docs-snippets")
let SOL = join(REPO, "packages", "cli", "src", "main.ts")

// How many pages are checked at the same time: each check is a bundler and a
// typechecker of its own.
const CHECKS_AT_ONCE = 4
// Where a page's app of several files is staged, below the page's folder.
let APP = "app"
// A relative import that names a file with an extension: an asset, unless the
// extension is a source module's.
let ASSET_IMPORT = /from\s+["'](\.{1,2}\/[^"']+\.\w+)["']/g
let SOURCE_EXTENSION = /\.(tsx?|jsx?)$/

// What is wrong with a block that names a file of an example app: null when
// the file holds the block, whole or as a part.
function drift(block: Block): string | null {
  if (block.code.trim() === "") return "the block is empty"
  if (block.with) {
    if (block.from) return "with and from exclude each other"
    if (!block.file) return "with needs file=<path>"
    if (!existsSync(join(REPO, block.with, "src"))) return `${block.with} is no app`
    if (existsSync(join(REPO, block.with, block.file))) return `${block.with}/${block.file} exists: use from=`
  }
  if (!block.from) return block.part ? "part needs from=<app>" : null
  if (!block.file) return "from needs file=<path>"
  let path = join(REPO, block.from, block.file)
  if (!existsSync(path)) return `${block.from}/${block.file} does not exist`
  let source = readFileSync(path, "utf8")
  let same = block.part ? source.includes(block.code) : source.trimEnd() === block.code.trimEnd()
  return same ? null : `differs from ${block.from}/${block.file}`
}

// Stage one page: a block-<line>.tsx per block, asset stand-ins beside them,
// and the index.tsx entry importing every block. The parts of one file are
// joined in page order: what a reader has after copying them. `shown` names
// the example files that some page shows whole; those a page does not show
// itself are staged beside its blocks. Returns the entry path.
function stagePage(page: string, blocks: Block[], shown: Map<string, Set<string>>): string {
  let dir = join(STAGE, page.replace(/\.md$/, ""))
  mkdirSync(dir, { recursive: true })
  // A page with a file of its own (no from, no with) builds an app that is
  // complete by itself: a file that only another page shows is missing there.
  let complete = blocks.some((block) => block.file && !block.from && !block.with)
  let apps = complete ? [] : blocks.flatMap((block) => block.from ?? block.with ?? [])
  for (let from of new Set(apps)) {
    for (let path of shown.get(from) ?? []) {
      mkdirSync(dirname(join(dir, APP, path)), { recursive: true })
      cpSync(join(REPO, from, path), join(dir, APP, path))
    }
  }
  let modules = new Map<string, string>()
  for (let block of blocks) {
    let name = block.file ? join(APP, block.file) : `block-${block.line}.tsx`
    let before = block.part ? (modules.get(name) ?? "") : ""
    modules.set(name, `${before}// ${page}:${block.line}\n${moduleOf(block)}\n`)
  }
  for (let [name, code] of modules) {
    mkdirSync(dirname(join(dir, name)), { recursive: true })
    writeFileSync(join(dir, name), code)
    for (let match of code.matchAll(ASSET_IMPORT)) {
      let asset = match[1]!
      if (SOURCE_EXTENSION.test(asset)) continue
      let path = join(dir, dirname(name), asset)
      mkdirSync(dirname(path), { recursive: true })
      writeFileSync(path, "")
    }
  }
  let entry = join(dir, "index.tsx")
  writeFileSync(entry, [...modules.keys()].map((name) => `import "./${name}"\n`).join(""))
  return entry
}

rmSync(STAGE, { recursive: true, force: true })
mkdirSync(STAGE, { recursive: true })
// The snippets are app code, so the stage is typed as a scaffolded app is:
// the repo's compiler options with the scaffold's types (flux's globals and
// the bundler's asset imports).
writeFileSync(
  join(STAGE, "tsconfig.json"),
  JSON.stringify({ extends: join(REPO, "tsconfig.json"), compilerOptions: { types: ["@solidrt/flux-types", "@solidrt/cli"] } }),
)

let failures = new Set<string>()
let fail = (page: string, message: string) => {
  failures.add(page)
  console.error(message)
}
let pages = new Map<string, Block[]>()
for (let page of PAGES.flatMap((pattern) => [...new Glob(pattern).scanSync({ cwd: REPO })]).sort()) {
  let markdown = readFileSync(join(REPO, page), "utf8")
  let { blocks, problems } = extractBlocks(page, markdown)
  for (let problem of problems) fail(page, problem)
  for (let block of blocks) {
    let problem = drift(block) ?? pictureProblem(block, markdown)
    if (problem) fail(page, `${page}:${block.line}: ${problem}`)
  }
  if (blocks.length > 0) pages.set(page, blocks)
}

// An example a page builds is shown completely: a source no page shows is a
// file its reader never makes.
let shown = new Map<string, Set<string>>()
for (let block of [...pages.values()].flat()) {
  if (!block.from || !block.file || block.part) continue
  shown.set(block.from, (shown.get(block.from) ?? new Set()).add(block.file))
}
for (let [from, files] of shown) {
  for (let source of new Glob("src/**/*.{ts,tsx}").scanSync({ cwd: join(REPO, from) })) {
    if (!files.has(source)) fail(from, `${from}/${source} is shown by no page`)
  }
}

let queue = [...pages].filter(([page]) => !failures.has(page))
async function checkPages() {
  for (let next = queue.shift(); next; next = queue.shift()) {
    let [page, blocks] = next
    let entry = stagePage(page, blocks, shown)
    let proc = Bun.spawn(["bun", SOL, "check", relative(REPO, entry)], { cwd: REPO, stdout: "pipe", stderr: "pipe" })
    let [code, out, err] = await Promise.all([proc.exited, new Response(proc.stdout).text(), new Response(proc.stderr).text()])
    console.log(`== ${page} (${blocks.length} block${blocks.length === 1 ? "" : "s"}): ${code === 0 ? "ok" : "failed"}`)
    if (code !== 0) fail(page, out + err)
  }
}
await Promise.all(Array.from({ length: CHECKS_AT_ONCE }, checkPages))

if (failures.size > 0) {
  console.error(`The snippets of these do not pass:\n  ${[...failures].join("\n  ")}`)
  process.exit(1)
}
console.log(`Checked the tsx snippets of ${pages.size} docs pages`)
