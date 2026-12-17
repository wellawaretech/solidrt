// GLSL comment removal (src/bundle/glsl-comments.ts): the comments go, the
// code, the whitespace and every line end stay, and a comment a template hole
// falls inside is kept whole.
import { test, expect } from "flux:test"
import { stripGlslComments } from "../src/bundle/glsl-comments.ts"
import { SCREEN_SIZE_GLSL } from "../../core/src/shaders.ts"

let strip = (source: string) => stripGlslComments([source])[0]!

test("a line comment goes, the spaces before it and its line end stay", () => {
  expect(strip("float a = 1.0; // the base\nfloat b;")).toBe("float a = 1.0; \nfloat b;")
  expect(strip("  // a whole line\n  float b;")).toBe("  \n  float b;")
  expect(strip("float a; // to the end")).toBe("float a; ")
})

test("a block comment becomes its line ends, or one space", () => {
  expect(strip("a/**/b")).toBe("a b")
  expect(strip("a /* x */ b")).toBe("a  b")
  expect(strip("float a; /* one\n   two\n */\nfloat b;")).toBe("float a; \n\n\nfloat b;")
  expect(strip("/* a /* b */c")).toBe(" c")
})

test("the line count is kept", () => {
  let source = "#version 300 es\n// intent\nprecision highp float;\n/* more\n   intent */\nvoid main() {}\n"
  let stripped = strip(source)
  expect(stripped).toBe("#version 300 es\n\nprecision highp float;\n\n\nvoid main() {}\n")
  expect(stripped.split("\n").length).toBe(source.split("\n").length)
})

test("code that is not a comment stays as written", () => {
  let source = "#define SCALE(x) \\\n  ((x) / 2.0)\n  float h = a / b * c;\n"
  expect(strip(source)).toBe(source)
})

test("comment markers inside comments do not nest or end early", () => {
  expect(strip("a; // b /* c\nd;")).toBe("a; \nd;")
  expect(strip("a; /* b // c */ d;")).toBe("a;  d;")
})

test("a backslash ending a line comment continues it", () => {
  expect(strip("a; // b \\\nc\nd;")).toBe("a; \n\nd;")
  expect(strip("a; // b \\\r\nc\r\nd;")).toBe("a; \r\n\r\nd;")
})

test("CR and CRLF end a line comment like LF", () => {
  expect(strip("float a; // c\rfloat b;\r")).toBe("float a; \rfloat b;\r")
  expect(strip("float a; // c\r\nfloat b; /* x\r\n y */\r\n")).toBe("float a; \r\nfloat b; \r\n\r\n")
})

test("a stray backslash before a comment stays apart from the line end", () => {
  expect(strip("float a; \\ // note")).toBe("float a; \\ ")
  expect(strip("#define A 1 \\ // note\nfloat y;")).toBe("#define A 1 \\ \nfloat y;")
})

test("an unclosed block comment stays for the driver to report", () => {
  expect(strip("a; /* never closed")).toBe("a; /* never closed")
})

test("comments between holes go, each piece on its own", () => {
  expect(stripGlslComments(["float a = ", "; // why\nfloat b = ", ";"])).toEqual(["float a = ", "; \nfloat b = ", ";"])
  expect(stripGlslComments(["", "// lead\n", ""])).toEqual(["", "\n", ""])
})

test("a comment a hole falls inside is kept whole", () => {
  expect(stripGlslComments(["a; // layer ", "\nb; // drop\n"])).toEqual(["a; // layer ", "\nb; \n"])
  expect(stripGlslComments(["/* from ", " to ", " */ c; /* x */"])).toEqual(["/* from ", " to ", " */ c; "])
})

test("core's own shader holds no comment, since no build strips it", () => {
  // shaders.ts defines the glsl tag rather than importing it, so the
  // production build's rule does not reach its templates.
  expect(strip(SCREEN_SIZE_GLSL)).toBe(SCREEN_SIZE_GLSL)
})
