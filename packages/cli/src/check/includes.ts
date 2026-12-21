// Narrow tsconfig include patterns to the declaration files they cover, as
// patterns relative to the same root. A directory ("src") covers its .d.ts
// files at any depth, a wildcard file segment ("src/**/*", "x/*.ts") the
// .d.ts files of the same folders, and a named file stays only if it is a
// .d.ts. Patterns use "/", as tsc's --showConfig prints them.
export function ambientIncludes(include: string[]): string[] {
  let patterns: string[] = []
  for (let spec of include) {
    let path = spec.replace(/\/+$/, "")
    let slash = path.lastIndexOf("/")
    let last = path.slice(slash + 1)
    if (last === "**") patterns.push(`${path}/*.d.ts`)
    else if (last.includes("*")) patterns.push(`${slash < 0 ? "." : path.slice(0, slash)}/*.d.ts`)
    else if (last.endsWith(".d.ts")) patterns.push(path)
    else if (!last.includes(".") || last === "." || last === "..")
      patterns.push(`${path}/**/*.d.ts`)
  }
  return patterns
}
