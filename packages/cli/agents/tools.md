# Writing a tool

Read this before writing a tool: a build-time script that an extension
ships (`<package>/tools/<name>.ts`) or that a project keeps for itself
(`scripts/<name>.ts`). The command reference is `sol tool` in cli's
AGENTS.md. The contract is typed and checked in `@solidrt/core/convert`
(`packages/core/src/convert.ts`); this file is the method.

## The shape

- A tool is one TypeScript file. `<name>.ts` runs under bun; `<name>.flux.ts`
  runs under the flux binary, for what only the runtime has (the image
  decoders, the texture encoder of `flux:image`). The suffix is the whole
  opt-in.
- An installed tool is `node_modules/@solidrt/<package>/tools/<name>.ts`
  and is named `<package>/<name>`; `bun run sol tool <package>/<name>
  [arguments]` runs it in the cwd. A project's own script runs by its path
  (`bun run sol tool ./scripts/<name>.ts [arguments]`). Keep it under
  `scripts/`, outside `src/` and `tests/`: a bun tool in the app's program
  makes `process` a typed global in app code, where it does not exist.
- A tool has two forms, and both call one function that does the work:
  - the hand-run form: its own arguments, its own usage on `--help`, an
    `-o <out>` for the output;
  - the converting form: `--convert <request file>` (below).
- Keep the conversion in a module the tool imports, not in the tool file:
  a build-time entry of the package (`@solidrt/3d/model`, say) lets a
  content server run the same converter.

## The bun surface

A bun tool is typechecked on the flux-typed program of its package, where
bun's own types cannot go (their globals collide with flux's). Take the
node surface a tool may use with one line at the top:

```ts
/// <reference types="@solidrt/cli/tool-env" />
```

It declares `readFileSync`, `writeFileSync` and `statSync` of `node:fs`,
`basename`, `dirname`, `extname` and `join` of `node:path`, `gunzipSync`
of `node:zlib`, and `process.argv` and `process.exit`. A tool that needs
more adds it to `packages/cli/tool-env.d.ts`, for every tool; do not
write a copy in a package. A flux tool needs none of it: it imports the
`flux:*` modules (`flux:fs`, `flux:path`, `flux:process`).

Check a tool with `bun run sol check <package>/tools/<name>.ts`.

## Converting: the contract

A tool that converts an asset declares so in `<name>.tool.json` beside its
script:

```json
{ "convert": 1, "writes": "sol3m", "sources": ["**/*.glb", "**/*.gltf"], "settings": ["textures"] }
```

- `convert`: the protocol version (`CONVERT_VERSION`, 1).
- `writes`: a short name of the format it writes, for listings.
- `sources` (optional): the patterns (matchesGlob's, from the project root)
  of the files the caller binds the tool to when no project rule names the
  file. Give one only where the extension has one meaning in an app
  (`.glb`, `.hdr`); an `.xml`, `.json` or `.png` gets none, and then only
  a project rule binds the tool.
- `settings` (optional): the groups of the project's `solidrt` key the
  tool reads (`"textures"`). On a change to one, the caller runs the tool
  again on every source it converts.
- `profile` (optional): `"production"` for a tool the caller runs in
  production flows only; in dev the caller ships the source as it is.

`toolDeclaration(json)` checks a parsed declaration; a test of the tool
runs it on the file.

The process protocol:

- The tool is run as `<host> <tool> --convert <request file>`, with the
  project root as its cwd. `convertRequestPath(argv)` gives the request
  file's path, or `undefined` for the hand-run form; it takes bun's
  `process.argv` and flux's `argv` alike.
- The request is JSON; `convertRequest(json)` checks it:
  - `source`: the file to convert, as its path from the project root,
    written with "/";
  - `output`: where to write the one output file;
  - `result`: where to write the result, as JSON;
  - `options`: the project's options for this source, `{}` without any;
  - `cache`: a directory of this tool, kept between runs, for partial
    results (an encoded image, keyed by what made it);
  - `project`, `profile` (`"dev"` or `"production"`), `version`.

  Every path but `source` is absolute. The caller creates `cache` and the
  directories of `output` and `result`; a tool creates only what it adds
  below `cache`.
- Check the options with `checkConvertOptions(request.options, [<the
  keys the tool takes>])`: an unknown key fails the conversion and names
  the key. The values are the tool's to check.
- Success is exit code 0 with `output` and `result` written. Write nothing
  else outside `cache`. Any other exit code is a failure, and stderr is
  its message: print one sentence that names the file and what is wrong,
  not a stack. stdout is progress.
- The result (`ConvertResult`, checked by `convertResult`) has three
  lists:
  - `inputs`: every file the tool read besides the source and
    package.json, as paths from the project root written with "/". On a
    change to one, the caller converts the source again.
  - `consumed`: the entries of `inputs` whose content is now inside the
    output (a glTF's `.bin` and images). The caller does not ship a
    consumed file under `assets/`. An input that was only read (a sheet a
    tool measures) stays out of this list and ships as before.
  - `cache`: the names of the files under `cache` that this conversion
    read or wrote, from the cache directory. The caller may delete a file
    under `cache` that no result lists.

  Each list names an entry once, and a path in it stays below its
  directory: no `..`, no root, no `\`, no `:` and no control character.
- One source gives one output file. A tool that makes several things
  writes one container.

A bun tool with both forms:

```ts
#!/usr/bin/env bun
/// <reference types="@solidrt/cli/tool-env" />

import { readFileSync, statSync, writeFileSync } from "node:fs"
import { checkConvertOptions, convertRequest, convertRequestPath } from "@solidrt/core/convert"
import type { ConvertResult } from "@solidrt/core/convert"
import { convertThing } from "../src/thing.ts"

// The largest source this tool reads: a source is outside input.
const MAX_SOURCE_BYTES = 64 * 1024 * 1024

let requestPath = convertRequestPath(process.argv)
if (requestPath !== undefined) {
  try {
    let request = convertRequest(JSON.parse(new TextDecoder().decode(readFileSync(requestPath))))
    checkConvertOptions(request.options, ["scale"])
    let scale = request.options.scale ?? 1
    if (typeof scale !== "number") throw new TypeError(`Option "scale" must be a number`)
    // `source` is a path from the project root, so this read relies on the
    // cwd being `request.project`, as the protocol says it is.
    let size = statSync(request.source).size
    if (size > MAX_SOURCE_BYTES) throw new RangeError(`${request.source} is ${size} bytes, over the limit of ${MAX_SOURCE_BYTES}`)
    writeFileSync(request.output, convertThing(readFileSync(request.source), scale))
    let result: ConvertResult = { inputs: [], consumed: [], cache: [] }
    writeFileSync(request.result, JSON.stringify(result))
  } catch (error) {
    console.error(error instanceof Error ? error.message : String(error))
    process.exit(1)
  }
} else {
  // The hand-run form: parse process.argv, call convertThing, write -o.
}
```

A flux tool is the same with `flux:fs` (`file(path).bytes()`,
`file(path).write(..)`) and `argv` and `exit` of `flux:process`.

Test the converting form as a user would meet it: write a request file
into a temporary directory, run the tool on it with `flux:subprocess`,
and read the output and the result. Remove the directory on every outcome.
