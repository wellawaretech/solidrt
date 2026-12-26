#!/usr/bin/env bun
//
// Makes the pictures of the website docs from the code blocks they stand
// below (```tsx picture=<name> size=<W>x<H>), so a picture always shows what
// its code draws. Renders only the blocks that changed, or all of them with
// --all, and removes the pictures no block names. Needs the dev client
// (`make client`).
//
// The JSX of the block gets a window of its size, with a dark background and
// a margin: the docs say so once, on the Elements page.

import { copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs"
import { dirname, join } from "node:path"
import { fileURLToPath } from "node:url"
import { Glob } from "bun"
import { BACKGROUND, MARGIN, PAGES, PICTURES, PICTURE_SOURCES, SCALE, extractBlocks, partsOf, pictureHash, picturePath, pictureSources, type Block } from "./docs-blocks.ts"

let REPO = join(dirname(fileURLToPath(import.meta.url)), "..")
let STAGE = join(REPO, ".solidrt-data", "docs-pictures")
let SOL = join(REPO, "packages", "cli", "src", "main.ts")
// How many renders run at the same time: each is a client of its own.
const RENDERS_AT_ONCE = 4

// The images that a block imports from beside it, and where they are.
let IMAGE_IMPORT = /from "\.\/([\w-]+\.png)"/g
let IMAGES = "packages/core/examples"

function appOf(block: Block): string {
  let { declarations, jsx } = partsOf(block)
  let { width, height } = block.picture!
  return `import { render as renderPicture, pct as pctOfWindow } from "@solidrt/core"
${declarations}
let Picture = () => (
  <>
${jsx}
  </>
)
renderPicture(() => (
  <window>
    <d-rect color="${BACKGROUND}" />
    <view width={pctOfWindow(100)} height={pctOfWindow(100)} designSize={[${width}, ${height}]}>
      <view position="relative" width={${width}} height={${height}} padding={${MARGIN}}>
        <Picture />
      </view>
    </view>
  </window>
))
`
}

let all = process.argv.includes("--all")
let sources = { ...pictureSources() }
let names = new Set<string>()
let queue: Block[] = []
for (let page of PAGES.flatMap((pattern) => [...new Glob(pattern).scanSync({ cwd: REPO })]).sort()) {
  let { blocks, problems } = extractBlocks(page, readFileSync(join(REPO, page), "utf8"))
  // Before anything is removed: a block that does not parse names no picture.
  if (problems.length > 0) throw new Error(problems.join("\n"))
  for (let block of blocks) {
    if (!block.picture) continue
    let { name } = block.picture
    if (names.has(name)) throw new Error(`Two blocks make the picture ${name}`)
    names.add(name)
    if (all || !existsSync(picturePath(name)) || sources[name] !== pictureHash(block)) queue.push(block)
  }
}

rmSync(STAGE, { recursive: true, force: true })
mkdirSync(join(REPO, PICTURES), { recursive: true })
let failed = false
async function renderPictures() {
  for (let block = queue.shift(); block; block = queue.shift()) {
    let { name, width, height } = block.picture!
    let dir = join(STAGE, name)
    mkdirSync(dir, { recursive: true })
    writeFileSync(join(dir, "index.tsx"), appOf(block))
    for (let match of block.code.matchAll(IMAGE_IMPORT)) copyFileSync(join(REPO, IMAGES, match[1]!), join(dir, match[1]!))
    let frames = join(dir, "frames")
    let size = `${width * SCALE}x${height * SCALE}`
    // The options of one still frame, taken when the app is at rest.
    let still = ["--settle", "--strict", "--size", size, "--duration", "1", "--fps", "1"]
    let proc = Bun.spawn(["bun", SOL, "render", join(dir, "index.tsx"), "--file", ...still, "--data-root", join(dir, "data"), "-o", frames], {
      cwd: dir,
      stdout: "pipe",
      stderr: "pipe",
    })
    let [code, out, err] = await Promise.all([proc.exited, new Response(proc.stdout).text(), new Response(proc.stderr).text()])
    let frame = code === 0 ? readdirSync(frames).find((file) => file.endsWith(".png")) : undefined
    if (!frame) {
      failed = true
      console.error(`${block.page}:${block.line}: the picture ${name} failed\n${out}${err}`)
      continue
    }
    copyFileSync(join(frames, frame), picturePath(name))
    sources[name] = pictureHash(block)
    console.log(`Made ${name}`)
  }
}
await Promise.all(Array.from({ length: RENDERS_AT_ONCE }, renderPictures))

for (let name of Object.keys(sources)) {
  if (names.has(name)) continue
  rmSync(picturePath(name), { force: true })
  delete sources[name]
}
let sorted = Object.fromEntries(Object.entries(sources).sort(([a], [b]) => (a < b ? -1 : 1)))
writeFileSync(join(REPO, PICTURE_SOURCES), JSON.stringify(sorted, null, 2) + "\n")
if (failed) process.exit(1)
