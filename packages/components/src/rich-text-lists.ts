// The rules of lists in a rich text document: which paragraphs are items, what
// their markers say, how far they are indented and what the editing keys do
// to them. Plain functions over block attributes; the editor measures and
// draws. The attribute names, the numbering and the keys are Quill's.

import type { AttributePatch, Attributes } from "./rich-text-document"

/** The deepest `indent` level (Quill's). */
const MAX_INDENT = 8

/** What a bullet item shows at every level: the bundled sans and serif fonts hold no other bullet. */
const BULLET = "\u2022"

/** The kind of list a paragraph is an item of, or null. */
export function listOf(block: Attributes): "bullet" | "ordered" | null {
  return block.list === "bullet" || block.list === "ordered" ? block.list : null
}

/** A paragraph's indent level: what the document says, kept to the levels there are. */
export function indentOf(block: Attributes): number {
  let level = block.indent
  if (typeof level !== "number" || Number.isNaN(level)) return 0
  return Math.max(0, Math.min(Math.trunc(level), MAX_INDENT))
}

/**
 * A patch for `formatBlock` that moves a paragraph `steps` levels to the right
 * (negative: to the left), between no indent and the deepest level:
 * `editor.formatBlock(indentBy(1))`.
 */
export function indentBy(steps: number): (block: Attributes) => AttributePatch {
  return (block) => {
    let level = indentOf({ indent: indentOf(block) + steps })
    return { indent: level === 0 ? null : level }
  }
}

/**
 * The marker of a list item. `list` identifies the items that belong
 * together at one level (they share an indent).
 */
export type ListMarker = { text: string; list: number }

/**
 * One marker per paragraph, null for one that is no list item. Numbers count
 * per level: an item restarts the levels below it, a paragraph outside a list
 * restarts them all, and a bullet does not interrupt the numbers of its level.
 */
export function listMarkers(blocks: readonly Attributes[]): (ListMarker | null)[] {
  // Per level: the last number given, and the list its items belong to.
  let numbers: number[] = []
  let lists: number[] = []
  let count = 0
  return blocks.map((block) => {
    let kind = listOf(block)
    if (kind === null) {
      numbers = []
      lists = []
      return null
    }
    let level = indentOf(block)
    numbers.length = Math.min(numbers.length, level + 1)
    lists.length = Math.min(lists.length, level + 1)
    let list = (lists[level] ??= count++)
    if (kind === "bullet") return { text: BULLET, list }
    let n = (numbers[level] = (numbers[level] ?? 0) + 1)
    return { text: NUMBER_STYLES[level % NUMBER_STYLES.length]!(n) + ".", list }
  })
}

// The number styles by level, repeated: 1, a, i.
const NUMBER_STYLES = [(n: number) => String(n), alphabetic, roman]

const ALPHABET_SIZE = 26
const LETTER_A = 97

// a to z, then aa, ab: CSS's lower-alpha.
function alphabetic(n: number): string {
  let out = ""
  for (let rest = n; rest > 0; rest = Math.floor((rest - 1) / ALPHABET_SIZE)) {
    out = String.fromCharCode(LETTER_A + ((rest - 1) % ALPHABET_SIZE)) + out
  }
  return out
}

const ROMAN: [number, string][] = [
  [1000, "m"],
  [900, "cm"],
  [500, "d"],
  [400, "cd"],
  [100, "c"],
  [90, "xc"],
  [50, "l"],
  [40, "xl"],
  [10, "x"],
  [9, "ix"],
  [5, "v"],
  [4, "iv"],
  [1, "i"],
]

// Roman numbers have no sign past this one: as in CSS, digits from there.
const ROMAN_MAX = 3999

function roman(n: number): string {
  if (n > ROMAN_MAX) return String(n)
  let out = ""
  for (let [value, letters] of ROMAN) {
    for (; n >= value; n -= value) out += letters
  }
  return out
}

/** What Enter does in an empty paragraph, when it is not a new line: an item leaves its list. */
export function enterPatch(block: Attributes): AttributePatch | null {
  return listOf(block) ? { list: null, indent: null } : null
}

/** What Backspace does at the start of a paragraph, when it does not merge it: one level less, then out of the list. */
export function backspacePatch(block: Attributes): AttributePatch | null {
  if (indentOf(block) > 0) return indentBy(-1)(block)
  return listOf(block) ? { list: null } : null
}

/**
 * What Tab (Shift+Tab with `back`) does to the paragraphs of the selection,
 * list items or not: the patch, or null when the key is not the list's - no
 * item among them, or nothing left to take back.
 */
export function tabPatch(
  blocks: readonly Attributes[],
  back: boolean,
): ((block: Attributes) => AttributePatch) | null {
  if (!blocks.some((b) => listOf(b))) return null
  if (back && !blocks.some((b) => indentOf(b) > 0)) return null
  return indentBy(back ? -1 : 1)
}
