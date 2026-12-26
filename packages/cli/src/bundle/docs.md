# sol bundle

{{ usage bundle }}

This command writes to `dist/bundle/`, or to the folder that you give with
`--output <dir>`:

| File | Content |
| --- | --- |
| `<name>.sol.js` | the bundle of the app |
| `isolates/<id>.js` | one file for each isolate module of the app |

With `--compile`, the command writes bytecode files (`.fluxbc`) instead.

Always move the full folder, not only the bundle file. A bundle that loads
without its `isolates/` folder does not have its isolates.

`--flux` makes a bundle for the [Flux runtime](/runtime/) alone, and not a
SolidRT app. Use it for scripts and servers with no UI. The name of the bundle
is then `<name>.flux.js`.

`--json` prints one JSON object on stdout. The dev server uses this option to
build the app again.
