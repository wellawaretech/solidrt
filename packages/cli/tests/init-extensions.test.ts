// What a selection of extensions decides in `sol init`
// (src/init/extensions.ts): the --with value, the starter and the lines of
// AGENTS.md.
import { expect, test } from "flux:test"
import { EXTENSIONS, parseExtensions, resolveMarkers, templateOf } from "../src/init/extensions.ts"

/** The keys of a --with value that parses. */
function keys(raw: string): string[] {
  let parsed = parseExtensions(raw)
  if ("error" in parsed) throw new Error(parsed.error)
  return parsed.extensions.map((ext) => ext.key)
}

/** What is wrong with a --with value. */
function error(raw: string): string {
  let parsed = parseExtensions(raw)
  if (!("error" in parsed)) throw new Error(`"${raw}" parsed`)
  return parsed.error
}

test("--with takes one or several extensions, in any order, once each", () => {
  expect(keys("router")).toEqual(["router"])
  expect(keys("components,router")).toEqual(["router", "components"])
  expect(keys("3d, 2d,3d")).toEqual(["2d", "3d"])
})

test("--with names the value it does not know, and the ones it does", () => {
  expect(error("router,comps")).toContain('"comps" is not one of router, components, 2d, 3d')
  expect(error("")).toContain('"" is not one of')
  expect(error("router,")).toContain('"" is not one of')
})

test("the starter combines the extensions that bring one", () => {
  let of = (...names: string[]) => templateOf(EXTENSIONS.filter((ext) => names.includes(ext.key)))
  expect(of()).toBe("default")
  expect(of("2d", "3d")).toBe("default")
  expect(of("router", "2d")).toBe("router")
  expect(of("components", "router")).toBe("router+components")
})

test("AGENTS.md keeps the lines of the selected extensions, without their markers", () => {
  let text = ["top", ...EXTENSIONS.flatMap(({ key }) => [`<!-- ${key}:begin -->`, `about ${key}`, `<!-- ${key}:end -->`]), "end", ""].join("\n")
  expect(resolveMarkers(text, [])).toBe("top\nend\n")
  expect(resolveMarkers(text, EXTENSIONS.filter((ext) => ext.key === "2d"))).toBe("top\nabout 2d\nend\n")
  expect(resolveMarkers(text, EXTENSIONS)).toBe("top\nabout router\nabout components\nabout 2d\nabout 3d\nend\n")
})
