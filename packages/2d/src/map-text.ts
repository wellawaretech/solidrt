// The text rule the atlas conversion shares: what counts as spacing in a
// map. Internal to the package: atlas-map.ts and tools/atlas.ts use it, and
// no runtime entry reaches it. How a message quotes the map's values is
// @solidrt/core/convert's (`show`, `cut`).

// The character codes of XML 1.0's spacing (S): space, tab, CR and LF.
// JSON's whitespace is the same four.
const SPACE = " ".charCodeAt(0)
const TAB = "\t".charCodeAt(0)
const CR = "\r".charCodeAt(0)
const LF = "\n".charCodeAt(0)

function isSpacing(code: number): boolean {
  return code === SPACE || code === TAB || code === CR || code === LF
}

/** Map text without the spacing around it: the four characters XML and
 * JSON count as spacing, and no other. JS's trim takes more (a no-break
 * space, U+3000, the line separators, a byte order mark), which neither
 * format counts as spacing. Linear in the text. */
export function stripSpacing(text: string): string {
  let start = 0
  let end = text.length
  while (start < end && isSpacing(text.charCodeAt(start))) start++
  while (end > start && isSpacing(text.charCodeAt(end - 1))) end--
  return text.slice(start, end)
}
