// Writes the project `sol init <dir> [--with <extensions>]` writes, without
// the install: `bun write-starter.ts <dir> [<extensions>]`. A script of the
// starter test (starters.test.ts), which runs on flux and has no node:fs.
import { parseExtensions } from "../src/init/extensions.ts"
import { writeProject } from "../src/init/project.ts"

let [dir, names] = process.argv.slice(2)
if (dir === undefined) throw new Error("Usage: bun write-starter.ts <dir> [<extensions>]")
let parsed = names === undefined ? { extensions: [] } : parseExtensions(names)
if ("error" in parsed) throw new Error(parsed.error)
await writeProject(dir, parsed.extensions)
