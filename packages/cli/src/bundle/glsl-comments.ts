// Removes the comments from GLSL source. A production build runs it over
// every shader it bundles (bundler.ts), so the shipped bytecode carries the
// code but not the intent its comments spell out. Everything else stays as
// written, whitespace included: tokens never merge, the preprocessor sees the
// same lines, and every line end stays where it was, so a driver's compile
// error cites the same line in a packed app as in dev.
//
// A `/* */` comment becomes the line ends it held, or one space when it held
// none (the GLSL spec reads a comment as a space). A line ends at LF, CR or
// CRLF, and a backslash before a line end continues a `//` comment onto the
// next line, as the spec splices lines before it removes comments.
//
// Pure (no Babel, no Bun), so the tests run it on flux.

/**
 * `parts` are a template's text pieces, a `${}` hole between each two (one
 * piece for a whole file); returns them with the comments removed. A comment
 * a hole falls inside is kept whole: removing it would turn the hole's value
 * into code.
 */
export function stripGlslComments(parts: string[]): string[] {
  let out: string[] = []
  // The comment being read, its text since it opened (or since the last
  // hole), and whether a hole fell inside it.
  let open: "//" | "/*" | null = null
  let body = ""
  let spansHole = false
  let last = parts.length - 1
  for (let [index, part] of parts.entries()) {
    let text = ""
    let close = () => {
      let lineEnds = body.match(/\r\n|\r|\n/g)?.join("") ?? ""
      if (spansHole) text += body
      else if (lineEnds) text += lineEnds
      else if (open === "/*" && !/\s$/.test(text)) text += " "
      open = null
      body = ""
      spansHole = false
    }
    let i = 0
    while (i < part.length) {
      let c = part[i]!
      let next = part[i + 1]
      if (open === null) {
        if (c === "/" && (next === "/" || next === "*")) {
          open = next === "/" ? "//" : "/*"
          body = c + next
          i += 2
        } else {
          text += c
          i++
        }
      } else if (open === "//") {
        // The line end closes the comment and stays, as code.
        if (c === "\n" || c === "\r") close()
        else {
          let lineEnd = next === "\r" && part[i + 2] === "\n" ? 2 : next === "\n" || next === "\r" ? 1 : 0
          let step = c === "\\" ? 1 + lineEnd : 1
          body += part.slice(i, i + step)
          i += step
        }
      } else if (c === "*" && next === "/") {
        body += "*/"
        i += 2
        close()
      } else {
        body += c
        i++
      }
    }
    if (open !== null) {
      if (index < last) {
        text += body
        body = ""
        spansHole = true
      } else if (open === "//") close()
      // An unclosed `/*` stays, for the driver to report as it does in dev.
      else text += body
    }
    out.push(text)
  }
  return out
}
