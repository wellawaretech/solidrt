# sol assets

{{ usage assets }}

The app names the file the artist exported (`assets/car.glb`,
`assets/sky.hdr`), and receives the runtime's own format for it under that
path (a `.sol3m`, a `.sol3e`). The conversion runs in the dev server and in
every build, never on the device, and a loader tells the format by content.
`sol assets` runs it by hand: it converts what is stale and prints one line
per file that is not plain.

```
assets/car.glb  3d/model -> sol3m  converted in 4.1 s
assets/car.bin  used by assets/car.gltf, not shipped
assets/sky.hdr  3d/environment -> sol3e  fresh
```

A tool is bound to a file by the rules in `solidrt.assets.files` in
package.json, the last matching rule winning, and else by the patterns the
installed tools declare: `3d/model` takes `.glb` and `.gltf`, `3d/splat`
`.ply`, `.splat` and `.spz`, `3d/environment` `.hdr`, and `cli/strip-glsl`
the shader files of a production flow. A rule names a tool, a script of
the project, or `false` to ship the file as it is:

```json
"solidrt": {
  "assets": {
    "files": [
      { "match": "assets/sprites/*.xml", "tool": "2d/atlas" },
      { "match": "assets/raw/**", "tool": false }
    ],
    "maxConversions": 8,
    "maxBatches": 64
  }
}
```

`maxConversions` and `maxBatches` bound the conversion loop (how many
times it converts one source, how many batches it runs): each a positive
integer, the defaults shown when it is null or left out; past either,
what is left is unsettled, and the command fails.

What a conversion consumed (a `.gltf`'s `.bin` and images) does not ship.
The converted files live in one cache per project,
`.solidrt-data/assets/`, which the dev server, `sol test`, `sol render` and
`sol pack` share: a second run of any of them converts nothing, so what
you test is what ships. `--output <dir>` writes the built tree to
`<dir>/assets/` (the demos build uses it), and `--json` prints it.

Writing a tool of your own: the CLI's agents/tools.md.
