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
  of the project's folder or of the nearest folder above it that has the
  package (Node's resolution: a workspace member finds the packages at the
  workspace root), and is named `<package>/<name>`; `bun run sol tool <package>/<name>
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

It declares `readFileSync`, `writeFileSync` and `statSync` (with
`{ throwIfNoEntry: false }`: undefined for a missing path) of `node:fs`,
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
  the key. Read each value with an option reader of the same entry:
  `booleanOption`, `positiveIntegerOption`, `finiteNumberOption` or
  `choiceOption(options, key, choices, fallback)`. Each gives the
  fallback for an absent or null option and throws `Option "<key>" must
  be ..., not <value>` for anything else; none coerces, so `"sh": "2"`
  and `"maxBytes": "64"` fail. Never `Number(..)` an option.
- Bound the source with `checkSourceSize(stat, maxBytes, option)` of
  the same entry, twice: on the stat before the read (`undefined` for a
  missing file), and on the bytes read (`{ isFile: true, size:
  bytes.length }`: the file can grow between). It throws the one set of
  messages every tool prints: `The source does not exist`, `The source
  is not a regular file` (a directory, a device or a pipe), and `The
  source is <n> bytes, over the limit of <maxBytes> (<option>)`.
  `option` is the bound as the running form spells it: `"maxBytes"` in
  the converting form, `"--max-bytes"` by hand. A fourth argument names
  another file in place of "The source" (the tool's word for its source,
  `"The map"`, or an input by its path, quoted with `cut`). `maxBytes`
  is an option of every tool, with a named default of the tool
  (`MAX_SOURCE_BYTES`), and the hand-run form takes it as
  `--max-bytes`. A tool that reads more files bounds each the same way,
  and all of them together with an option of its own (`maxTotalBytes`);
  a bound on what the source expands to (an inflated stream, the pixels
  a header claims) is an option of its own (`maxInflatedBytes`,
  `maxPixels`), checked before the allocation. Read the bytes as the
  host gives them: under bun a `readFileSync` result is a `Uint8Array`
  already, and a copy doubles the memory of a large source.
- The hand-run form reads each count flag (`--max-bytes`,
  `--max-pixels`) with `countFlag(flag, value)`: decimal digits only, a
  positive integer, else a TypeError `<flag> takes a positive whole
  number in decimal digits, not <value>`. It prints that message and
  the usage. Never `Number(..)` a flag.
- Success is exit code 0 with `output` and `result` written. Write nothing
  else outside `cache`. Any other exit code is a failure: print one
  sentence that says what is wrong, not a stack, with `console.error`, as
  the last thing before the exit (`errorMessage(error)` of the same
  entry gives what a caught value says). Do not name the source: the
  stage puts its path in front of the message (and of each progress
  line). Name a file only when it is another one, an input the fault is
  in (`assets/tri.bin is ... bytes, over the limit of ... (maxBytes)`).
  A request file that does not read as a request is such a file: put
  its path in front (`<request file>: Convert request: ...`). The
  hand-run form names its input in front itself. Quote any outside value in a
  message with `show` (a value) or `cut` (text) of the same entry: cut
  short, its control characters escaped, so one bad name cannot flood the
  log or forge a line. stdout is progress. The message is the tool's
  stderr, where `console.error` and `console.warn` print under bun and
  under flux alike.
- Start no process that outlives the tool. The stage starts the tool as
  the head of a group (a process group on Unix, a job object on
  Windows) that holds every process the tool starts: at the tool's bound
  and at a stop they end with it, and when the tool exits what it left
  running is ended, and logged as `<path>: the tool left processes in
  its group; the group was ended`. On Unix a process that leaves the group by
  its own call (`setsid`, a daemon) is out of reach once it has left the
  tool's tree too. A tool that kills its own tree through `flux:process`
  `descendants()` leaves the entries marked `guard`: each one ends a
  group (one the tool started with `group: true`) once the tool is gone.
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
import {
  checkConvertOptions,
  checkSourceSize,
  convertRequest,
  convertRequestPath,
  errorMessage,
  finiteNumberOption,
  positiveIntegerOption,
} from "@solidrt/core/convert"
import type { ConvertRequest, ConvertResult } from "@solidrt/core/convert"
import { convertThing } from "../src/thing.ts"

// The largest source this tool reads, the default of `maxBytes`: a source
// is outside input.
const MAX_SOURCE_BYTES = 64 * 1024 * 1024

function fail(message: string): never {
  console.error(message)
  process.exit(1)
}

let requestPath: string | undefined
try {
  requestPath = convertRequestPath(process.argv)
} catch (error) {
  fail(errorMessage(error))
}
if (requestPath !== undefined) {
  // A request file that is not one is named in front.
  let request: ConvertRequest
  try {
    request = convertRequest(JSON.parse(new TextDecoder().decode(readFileSync(requestPath))))
  } catch (error) {
    fail(`${requestPath}: ${errorMessage(error)}`)
  }
  try {
    checkConvertOptions(request.options, ["scale", "maxBytes"])
    let scale = finiteNumberOption(request.options, "scale", 1)
    let maxBytes = positiveIntegerOption(request.options, "maxBytes", MAX_SOURCE_BYTES)
    // `source` is a path from the project root, so this read relies on the
    // cwd being `request.project`, as the protocol says it is.
    let stat = statSync(request.source, { throwIfNoEntry: false })
    checkSourceSize(stat && { isFile: stat.isFile(), size: stat.size }, maxBytes, "maxBytes")
    let bytes = readFileSync(request.source)
    checkSourceSize({ isFile: true, size: bytes.length }, maxBytes, "maxBytes")
    writeFileSync(request.output, convertThing(bytes, scale))
    let result: ConvertResult = { inputs: [], consumed: [], cache: [] }
    writeFileSync(request.result, JSON.stringify(result))
  } catch (error) {
    // One sentence; the stage puts the source's path in front.
    fail(errorMessage(error))
  }
} else {
  // The hand-run form: parse process.argv (`--max-bytes` read with
  // countFlag), bound the input the same way with the option spelled
  // "--max-bytes", call convertThing, write -o, and put the input's path
  // in front of a failure's message.
}
```

A flux tool is the same with `flux:fs` (`file(path).stat()` for the
bound, `file(path).bytes()`, `file(path).write(..)`) and `argv` and
`exit` of `flux:process`.

Test the converting form as a user would meet it: write a request file
into a temporary directory, run the tool on it with `flux:subprocess`,
and read the output and the result. Remove the directory on every outcome
with `rm(dir, { recursive: true, force: true })` of `flux:fs`, in a
`finally`.

## How the asset stage runs a tool

The caller of the contract is the asset stage (cli agents/assets.md): every
flow (the dev server, `sol test`, `sol render`, `sol pack`, `sol assets`)
binds each file under `assets/` to a tool and converts it.

- A file is bound by the project's rules (`solidrt.assets.files`) first, then
  by the `sources` of the installed tools' declarations. A project's own
  script is bound by a rule only (`"tool": "./scripts/rig.flux.ts"`), and
  needs its `.tool.json` beside it all the same.
- The stage bundles each tool it binds into one plain-JS file (`sol
  assets --prepare`) and keys every conversion on that bundle's hash: a
  change to the tool's code, or to a module it imports, converts its
  sources again. Package versions say nothing here (all are `0.0.0` in a
  checkout).
- A conversion's key also holds the source's bytes, the rule's
  `options`, the value of each declared `settings` group and, for a tool
  with a `profile`, the flow's profile. The files the result lists in
  `inputs` are hashed beside it; a change to one converts again.
- A file the conversion depends on that changed while the tool ran (its
  modification time and its content differ from before the run; for a
  file the stage did not know before the run, a time less than a tenth
  of a second before its start, or later) converts the source again once
  the files held still for a tenth of a second, three runs at most. That
  is the source, the tool, package.json for a tool with `settings`, and
  every file in `inputs`; a failed run reports none, so every file under
  `assets/` counts. A tool that writes back the bytes it read changes
  nothing. One that still changes leaves the source `unsettled`: no
  record, `sol assets` and the build flows fail and name the file, and
  the dev server converts it again only once a file it depends on
  changes after its last run. So a tool never writes a file it reads.
- Flux tools run one at a time (the texture encoder is parallel inside);
  bun tools four at a time. Each runs under a bound, a rule's `timeoutMs`
  or ten minutes, and is killed past it with every process it started;
  the dev server stops a running tool the same way when it stops. Its
  output is read until it exits and half a second past that: a process
  that left the tool's group and holds its output does not hold the
  conversion.
- `cache` is `.solidrt-data/assets/cache/<tool>/`, one folder per tool,
  shared by all its sources and kept between runs. After a run that left
  nothing stale the stage deletes the files there that no current result
  lists and that are older than a minute, unless a conversion of any
  process is running then. So list every file a conversion used, read or
  written.
- A tool's stdout shows in the flow's log, each line after the source's
  path; on a failure its message (above) is what the flow prints (and the
  dev server's BSOD, for a source with no earlier result). On a success
  its stderr (a `console.warn`) shows in the log too, after its exit,
  each line after the source's path; past 65536 characters it is cut. Name the
  source in a progress line, not `output`: that is a work file of the
  stage.
