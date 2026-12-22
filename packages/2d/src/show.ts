// The text rules the atlas conversion shares: what counts as spacing in a
// map, and how a message words outside input (a frame name, a value of the
// map, an XML parser's message): quoted cut, so that a hostile map cannot
// flood the log, with its control characters escaped, so that it cannot
// forge a log line or drive the terminal; and counts with their nouns.
// Internal to the package: atlas-map.ts and tools/atlas.ts use it, and no
// runtime entry reaches it. It is not part of the build-time entry's
// surface.

// How many characters of an outside value a message quotes: enough to
// recognise a frame name or a value, short enough that a 200000-character
// name does not print a 200 KB line.
const SHOWN_TEXT_MAX = 200

// The characters a message never prints raw: the C0 controls, DEL, the C1
// controls (NEL among them) and the line and paragraph separators. Raw,
// they end the line (a forged log line after it) or drive the terminal
// (ESC, BEL).
const CONTROL = /[\u0000-\u001f\u007f-\u009f\u2028\u2029]/g

// The short escapes JSON writes; every other control is \uXXXX.
const SHORT_ESCAPES = new Map([
  ["\n", "\\n"],
  ["\r", "\\r"],
  ["\t", "\\t"],
])

function escapeControls(text: string): string {
  return text.replace(
    CONTROL,
    (c) => SHORT_ESCAPES.get(c) ?? `\\u${c.charCodeAt(0).toString(16).padStart(4, "0")}`,
  )
}

/** Outside text as a message quotes it: cut at SHOWN_TEXT_MAX characters,
 * its control characters escaped, so that it prints as one line. */
export function cut(text: string): string {
  return text.length > SHOWN_TEXT_MAX
    ? `${escapeControls(text.slice(0, SHOWN_TEXT_MAX))}...`
    : escapeControls(text)
}

// What a message says for a value that neither JSON nor String can write
// (an array nested 100000 deep overflows the stack in both).
const UNQUOTABLE = "(a value that cannot be quoted)"

/** An outside value as a message quotes it: a number as JS writes it,
 * else its JSON where it has one, else what String makes of it, cut and
 * escaped. Never throws: a value that neither can write is a fixed
 * phrase, so a message about a bad map is always made. */
export function show(value: unknown): string {
  // A number as JS writes it: JSON writes Infinity and NaN as null.
  if (typeof value === "number") return String(value)
  try {
    let json = JSON.stringify(value)
    if (json !== undefined) return cut(json)
  } catch {
    // Too deep, or no JSON form: String's next.
  }
  try {
    return cut(String(value))
  } catch {
    return UNQUOTABLE
  }
}

/** A count with its noun, plural unless the count is 1: "1 frame", "3
 * frames". */
export function plural(count: number, noun: string): string {
  return `${count} ${noun}${count === 1 ? "" : "s"}`
}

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
