// The fenced `tsx` blocks of the website docs: how a page writes them, and how
// a block with a picture relates to that picture. Shared by the check of the
// blocks (check-docs-snippets.ts, which documents the fence words) and the
// script that makes the pictures (build-docs-pictures.ts).

import { createHash } from "node:crypto"
import { existsSync, readFileSync } from "node:fs"
import { dirname, join } from "node:path"
import { fileURLToPath } from "node:url"

let REPO = join(dirname(fileURLToPath(import.meta.url)), "..")
// The pages with checked blocks: the website's own, and the package docs that
// it publishes in simplified English (PUBLISHED in website/src/build.ts).
export let PAGES = ["docs/**/*.md", "packages/core/docs/*.md", "packages/cli/README.md", "packages/cli/src/*/docs.md"]

// The fence opener of a checked block, with its info string's words.
let FENCE_OPEN = /^```tsx(?:\s+(.*))?$/
let FENCE_INDENTED = /^\s+```tsx/
let FENCE_CLOSE = /^```\s*$/
const OPT_OUT = "nocheck"
// The block is an excerpt of the file it names, not the whole of it.
const PART = "part"
let SIZE = /^([1-9]\d*)x([1-9]\d*)$/

// The pictures, as the site serves them, and the source each was made from.
// Twice the size they show at, which the name tells the site.
export const PICTURES = "website/assets/images/core"
export const PICTURE_SOURCES = "website/pictures.json"
// Pixels of a picture for each logical point.
export const SCALE = 2
// The background, and the margin around the element in logical points.
export const BACKGROUND = "#141a29"
export const MARGIN = 20
let pictureFile = (name: string) => `${name}@2x.png`

export type Block = {
  page: string
  line: number
  code: string
  file?: string
  from?: string
  with?: string
  part: boolean
  picture?: { name: string; width: number; height: number }
}

// The checked blocks of a page, and what is wrong with its fences.
export function extractBlocks(page: string, markdown: string): { blocks: Block[]; problems: string[] } {
  let blocks: Block[] = []
  let problems: string[] = []
  let open: { line: number; words: string[]; body: string[] } | null = null
  for (let [index, line] of markdown.split("\n").entries()) {
    let at = `${page}:${index + 1}`
    if (!open) {
      let match = FENCE_OPEN.exec(line)
      if (match) open = { line: index + 1, words: (match[1] ?? "").split(/\s+/).filter(Boolean), body: [] }
      else if (FENCE_INDENTED.test(line)) problems.push(`${at}: an indented tsx block is not checked`)
    } else if (FENCE_CLOSE.test(line)) {
      let block: Block = { page, line: open.line, code: open.body.join("\n"), part: false }
      let optOut = false
      let picture: string | undefined
      let size: RegExpExecArray | null = null
      for (let word of open.words) {
        let [key, value] = word.split("=")
        if (word === OPT_OUT) optOut = true
        else if (word === PART) block.part = true
        else if (key === "file" && value) block.file = value
        else if (key === "from" && value) block.from = value
        else if (key === "with" && value) block.with = value
        else if (key === "picture" && value) picture = value
        else if (key === "size" && value && (size = SIZE.exec(value))) continue
        else problems.push(`${page}:${open.line}: unknown fence word "${word}"`)
      }
      if (picture && size && !optOut) block.picture = { name: picture, width: Number(size[1]), height: Number(size[2]) }
      else if (picture || size) problems.push(`${page}:${open.line}: a picture takes picture=<name> and size=<W>x<H>, and no nocheck`)
      if (!optOut) blocks.push(block)
      open = null
    } else {
      if (FENCE_OPEN.test(line)) problems.push(`${page}:${open.line}: the block is not closed before ${at}`)
      open.body.push(line)
    }
  }
  if (open) problems.push(`${page}:${open.line}: the block is not closed`)
  return { blocks, problems }
}

// The JSX that a block ends with, after its declarations: the line that opens
// it stands at the start of a line, below an empty one.
let CLOSING_JSX = /(?<=^|\n\n)<[\s\S]*$/

// The block as a module. Its closing JSX is a statement of its own: without
// the semicolon, the parser reads its "<" as "less than".
export function moduleOf(block: Block): string {
  return block.code.replace(CLOSING_JSX, (jsx) => `;${jsx}`)
}

// The declarations of a block and the JSX below them, for a script that puts
// the JSX in a component.
export function partsOf(block: Block): { declarations: string; jsx: string } {
  let jsx = CLOSING_JSX.exec(block.code)?.[0]
  if (!jsx) throw new Error(`${block.page}:${block.line}: a block with a picture ends with JSX`)
  return { declarations: block.code.slice(0, -jsx.length), jsx }
}

export function pictureHash(block: Block): string {
  return createHash("sha256").update(JSON.stringify([block.code, block.picture, SCALE, BACKGROUND, MARGIN])).digest("hex")
}

export function picturePath(name: string): string {
  return join(REPO, PICTURES, pictureFile(name))
}

let sources: Record<string, string> | undefined
export function pictureSources(): Record<string, string> {
  let path = join(REPO, PICTURE_SOURCES)
  return (sources ??= existsSync(path) ? JSON.parse(readFileSync(path, "utf8")) : {})
}

// What is wrong with the picture of a block: null when the page shows it and
// it was made from the block as it is.
export function pictureProblem(block: Block, markdown: string): string | null {
  if (!block.picture) return null
  let { name } = block.picture
  if (!markdown.includes(`](/images/core/${pictureFile(name)})`)) return `the page does not show /images/core/${pictureFile(name)}`
  if (existsSync(picturePath(name)) && pictureSources()[name] === pictureHash(block)) return null
  return `the picture ${name} is older than the block: run bun scripts/build-docs-pictures.ts`
}
