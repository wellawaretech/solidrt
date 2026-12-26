# Assets

Put the files of your app in the `assets/` folder. Each file in this folder
ships with the app. Some files must have a conversion before a device can
use them. SolidRT does this conversion for you.

## Name the source file

Put the source file in `assets/`. Use the path of the source file in your
code. The dev server and the build convert the file. The app gets the
converted file at the same path.

For example, put the model `car.glb` in `assets/`. Then load it:

```tsx
import { loadModel } from "@solidrt/3d"

let car = await loadModel("assets/car.glb")
```

The device does not get the glTF file. It gets a `.sol3m` model file at
the same path. The conversion runs on your computer, in the dev server and
in each build. It does not run on the device.

These files have a conversion by default:

| Files | Tool | The app gets |
|---|---|---|
| `.glb`, `.gltf` | `3d/model` | a `.sol3m` model, with compressed textures |
| `.ply`, `.splat`, `.spz` | `3d/splat` | a `.sol3s` splat cloud |
| `.hdr` | `3d/environment` | a `.sol3e` environment |
| `.glsl`, `.vert`, `.frag` | `cli/strip-glsl` | the shader without comments (in a production build only) |
| `.skeleton.json` | `2d/skeleton` | a `.sol2s` skeleton |

A `.gltf` file can refer to a `.bin` file and to image files. These files
are in the converted model. They do not ship as separate files.

Each other file ships as it is.

Your app can load an image that a model also uses. In this case, write a
rule with `"tool": false` for the image. If you do not write the rule,
the image does not ship:

```json
{ "match": "assets/textures/logo.png", "tool": false }
```

## Write a rule

Write the rules in the `files` list of the `solidrt.assets` key of
`package.json`. Use a rule for a file that has no default tool. Use a rule
to change a default:

```json
"solidrt": {
  "assets": {
    "files": [
      { "match": "assets/sprites/*.xml", "tool": "2d/atlas" },
      { "match": "assets/scan.ply", "tool": "3d/splat", "options": { "sh": 2 } },
      { "match": "assets/raw/**", "tool": false }
    ]
  }
}
```

- `match` is a pattern or a list of patterns. A pattern starts at the
  project folder.
- `tool` is the name of a tool or the path of a script in your project.
  `false` ships the file as it is.
- `options` go to the tool.
- `timeoutMs` is the maximum time of one conversion. The default is ten
  minutes.

These tools have no default. Write a rule to use them:

| Tool | Files | The app gets |
|---|---|---|
| `2d/atlas` | a sprite sheet map from TexturePacker (JSON), DragonBones (JSON) or Starling (XML) | the frame table of the sheet, at the path of the map |

The `2d/atlas` tool reads an XML map with the XML parser of bun. For an
XML map, use bun 1.4 or a later version. A JSON map has no minimum
version.

A skeleton source names its sprite sheet map. The `2d/skeleton` tool
reads that map itself. The map ships as before: write a `2d/atlas` rule
for it to give the app its frame table. When the map changes, the tool
converts the skeleton again. Load the skeleton with `loadSkeleton`:

```tsx nocheck
import { addSkeleton, createMixer, loadSkeleton } from "@solidrt/2d"

let hero = addSkeleton(layer, await loadSkeleton("assets/hero.skeleton.json"), { pages: [atlas] })
createMixer(hero).play("walk")
```

Read the frame table as JSON, and give it to `namedFrames`:

```tsx
import { decodeImage } from "@solidrt/core"
import { createAtlas, namedFrames } from "@solidrt/2d"
import { file } from "flux:fs"

let atlas = createAtlas(decodeImage(await file("assets/sprites/hero.png").bytes()))
let frames = namedFrames(atlas, await file("assets/sprites/hero.xml").json())
```

When more than one rule agrees with a file, the last rule applies. To stop
all conversions, write one rule: `{ "match": "assets/**", "tool": false }`.

A pattern that agrees with no file is an error. A tool that does not exist
is an error.

## Give options to a tool

Write the options of a tool in the `options` of its rule. A tool checks
each option. An option that the tool does not know is an error. A value
of the wrong type is an error: `"sh": "2"` is an error, `"sh": 2` is
correct.

Each tool has the option `maxBytes`. It is the maximum size of the source
file, in bytes. A larger source is an error. These options are
important:

| Tool | Options |
|---|---|
| `3d/model` | `compress` (true or false: compress the textures), `maxBytes` (the model and each file that it refers to), `maxTotalBytes` (the model and all the files that it refers to, together) |
| `3d/splat` | `sh` (0, 1, 2 or 3: the bands of spherical harmonics), `shEncoding` (`"pq"` or `"u8"`), `keepOrientation`, `antialiased`, `maxBytes`, `maxInflatedBytes` (the maximum size of a `.spz` file after decompression) |
| `3d/environment` | `size` (the edge of a cube face: 16, 32, 64, 128, 256, 512 or 1024), `maxBytes`, `maxPixels` (the maximum number of pixels of the panorama) |
| `2d/atlas` | `spreadPivots` (true or false: copy the pivot of the first frame of a numbered sequence to the other frames), `maxBytes` |
| `2d/skeleton` | `rate` (the keys per second of a curved animation after the conversion; default 30), `spreadPivots` (as for `2d/atlas`), `maxBytes`, `maxMapBytes` (the maximum size of the map) |
| `cli/strip-glsl` | `maxBytes` |

These are the default limits:

| Tool | `maxBytes` | Other limits |
|---|---|---|
| `3d/model` | 1 GiB | `maxTotalBytes`: 2 GiB |
| `3d/splat` | 3 GiB | `maxInflatedBytes`: 1 GiB |
| `3d/environment` | 1 GiB | `maxPixels`: 134217728 (a panorama of 16384 x 8192 pixels) |
| `2d/atlas` | 16 MiB | |
| `2d/skeleton` | 16 MiB | `maxMapBytes`: 16 MiB |
| `cli/strip-glsl` | 16 MiB | |

For example:

```json
{ "match": "assets/sky.hdr", "tool": "3d/environment", "options": { "size": 256 } }
```

The functions that load a converted file in the app also have the
option `maxBytes`. It is the maximum size of the file, in bytes. A
larger file is an error, before the app reads it. These are the default
limits:

| Function | Default `maxBytes` |
|---|---|
| `loadModel` | `MAX_MODEL_FILE_BYTES`: 1 GiB |
| `loadSplat` | `MAX_SPLAT_FILE_BYTES`: 1 GiB |
| `loadEnvironment` | `MAX_ENVIRONMENT_FILE_BYTES`: 256 MiB |
| `loadSkeleton` | `MAX_SKELETON_FILE_BYTES`: 64 MiB |

## Set the limits of a conversion loop

A build converts in a loop. The loop converts the files that changed.
Then it looks again. A conversion can change a file, so the loop can find
more work. The loop has two limits:

- `maxConversions` is the maximum number of conversions of one file in one
  loop. The default is 8.
- `maxBatches` is the maximum number of steps of one loop. The default is
  64.

Write the limits beside `files`:

```json
"assets": { "files": [], "maxConversions": 4, "maxBatches": 16 }
```

Each limit must be a positive integer. If a limit is null or not there,
the loop uses the default. When the loop gets to a limit, it
stops. The files that it did not convert are "unsettled", and the message
names the limit. Change a file of the conversion, start a reload, or run
`sol assets` to convert them again. Make a limit larger only when your
conversions change many files in many steps.

One more limit applies to each conversion. The result of a conversion has
three lists: the files that the tool read, the files that it consumed, and
its cache files. `maxFilesPerConversion` is the maximum number of files in
each list. The default is 4096. The rules are the same as for the loop
limits. If a result lists more files, the conversion fails and the message
names the limit. Make the limit larger only for a source that reads more
files, for example a model with thousands of images.

## Convert by hand

Each build converts the files that changed. You do not have to run a
command. To see what each file ships as, run this command:

```sh
bun run sol assets
```

The command writes one line for each file that is not plain. The lines
go to stderr:

```
assets/car.glb  3d/model -> sol3m  converted in 4.1 s
assets/car.bin  used by assets/car.gltf, not shipped
```

If a conversion fails, the command and the build fail. If a file changes
while the tool reads it, the tool runs again. If the file continues to
change, the command fails. Run the command again when the file is stable.

## Serve the files without a conversion

To serve `assets/` as it is, give `--raw-assets` to `sol run` or `sol
server`. No tool converts a file. `sol demo` does this, because a demo
project contains files that are already converted.

## The cache

The converted files are in `.solidrt-data/assets/` in your project. The dev
server, `sol test`, `sol render` and `sol pack` use this one cache. A file
converts again only when it changes, or when its tool or its settings
change. What you test is what ships.

## While a conversion runs

The first conversion of a large model can take a minute. The dev server
waits for it before it starts the app. The log shows the progress.

When you save a file that has a converted version, the app does not wait.
It keeps the earlier version. When the conversion is complete, the app
loads again with the new version.

If the conversion fails, the app keeps the earlier version, and the log
shows the error. The dev server tries again when a file in `assets/`
changes. If a file continues to change while the tool reads it, the dev
server does not try to convert that source again. The log and `sol
assets` name the file that changes. The dev server converts the source
again when you save one of the files of the conversion again. If the
conversions of two files change each other's files, the dev server
converts each file some times (`maxConversions`). Then it does not try
again. A reload that you start tries again.

A reload that you start (the `reload` tool of `sol mcp`, or `reload` in
the terminal of the dev server) waits for the conversion. Then the app
loads with the new version. If you save a file while the reload waits, the app
loads your save immediately, with the earlier version. Then the reload
loads the new version.
