# sol bundle

{{ usage bundle }}

This command makes one JavaScript file from the source files of the app. It
writes to `dist/bundle/`, or to the folder that you give with `--output`:

| File | Content |
| --- | --- |
| `<name>.sol.js` | the bundle of the app |
| `isolates/<id>.js` | one file for each isolate module of the app |

With `--compile`, the command writes bytecode files (`.fluxbc`) instead. If the
file that you give is a finished bundle (`<name>.sol.js`), the command compiles
that bundle to bytecode.

Always move the full folder, not only the bundle file. A bundle that loads
without its `isolates/` folder does not have its isolates.

`--flux` makes a bundle for the [Flux runtime](/runtime/) alone, and not a
SolidRT app. Use it for scripts and servers with no UI. The name of the bundle
is then `<name>.flux.js`.

## Options

{{ options bundle }}

| Option | Description |
| --- | --- |
| `-o, --output <dir>` | The output folder. The default is `dist/bundle`. For a finished bundle, it is the folder of that bundle. |
| `-m, --minify` | Makes the output smaller. |
| `-d, --dev` | Uses the development build of SolidJS. The default is the production build. |
| `--compile` | Compiles the output to bytecode. |
| `-f, --flux` | Makes a bundle for the Flux runtime alone. The entry must be a `.ts` or `.js` file. |
| `--stdout` | Prints the bundle, and writes no files. The isolates are not in the output. |
| `--json` | Prints the bundle, its manifest and its isolates as one JSON object. The dev server uses this option. |
| `--project` | Uses the file as the entry of the project in the current folder. |
| `--file` | Uses the file alone and ignores the project in the current folder. |
