// createTextBuffer's maxLength: the cut falls between graphemes, and only the
// start of the inserted text that the limit leaves room for is looked at.

import { test, expect } from "@solidrt/test"
import { createTextBuffer } from "@solidrt/core/text-input"

const FAMILY = "\u{1F468}\u200D\u{1F469}\u200D\u{1F467}"

function typed(text: string, max: number, before = ""): string {
  let buffer = createTextBuffer({ maxLength: () => max, defaultValue: before })
  buffer.insertText(text)
  return buffer.value()
}

test("the cut falls between graphemes", () => {
  expect(typed("abcd", 3)).toBe("abc")
  expect(typed("a" + FAMILY, 1 + FAMILY.length)).toBe("a" + FAMILY)
  expect(typed("a" + FAMILY, FAMILY.length)).toBe("a")
  expect(typed("ae\u0301b", 2)).toBe("a")
  expect(typed("cd", 3, "ab")).toBe("abc")
})

test("no room inserts nothing", () => {
  expect(typed("abc", 0)).toBe("")
  expect(typed("c", 2, "ab")).toBe("ab")
  expect(typed("abc", NaN)).toBe("")
})

test("what is past the cut is not looked at", () => {
  // Half of a surrogate pair is no text: shaping it throws.
  expect(typed("ab\uD83D", 1)).toBe("a")
  expect(typed("abcd\uD83D", 1)).toBe("a")
})
