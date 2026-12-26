# sol assets

{{ usage assets }}

This command converts the files in the `assets/` folder of the project into
the files that the app receives.

The app names the file that the artist exported, for example `assets/car.glb`
or `assets/sky.hdr`. Under the same path, the app receives the format of the
runtime, for example a `.sol3m` or a `.sol3e`. A loader identifies the format
from the content of the file, not from its name.

The dev server and every build do this conversion. The device never does it.
`sol assets` runs the conversion by hand. It converts the files that are not
up to date. It prints one line for each file that does not ship as it is:

```
assets/car.glb  3d/model -> sol3m  converted in 4.1 s
assets/car.bin  used by assets/car.gltf, not shipped
assets/sky.hdr  3d/environment -> sol3e  fresh
```

## Options

{{ options assets }}

| Option | Description |
| --- | --- |
| `-o, --output <dir>` | Writes all the files that ship to `<dir>/assets/`. The folder must be empty, absent, or the output of an earlier run. |
| `-d, --dev` | Converts for development: the tools that are only for production do not run. The default is production. |
| `--json` | Prints the files that ship as one JSON object. The lines about the conversion go to stderr. |

## Which tool converts a file

The rules in `solidrt.assets.files` in package.json select the tool for a
file. When more than one rule matches, the last one applies. When no rule
matches, the patterns of the installed tools apply:

| Tool | Files |
| --- | --- |
| `2d/skeleton` | `.skeleton.json` |
| `3d/model` | `.glb`, `.gltf` |
| `3d/splat` | `.ply`, `.splat`, `.spz` |
| `3d/environment` | `.hdr` |
| `cli/strip-glsl` | `.glsl`, `.vert`, `.frag`, in production builds only |

A rule names a tool or a script of the project. The value `false` ships the
file as it is:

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

Two settings limit the conversion loop. Each one is a positive integer. The
default applies when the setting is `null` or absent.

| Setting | Default | What it limits |
| --- | --- | --- |
| `maxConversions` | 8 | how many times the loop converts one source |
| `maxBatches` | 64 | how many batches the loop runs |

When the loop reaches a limit, the sources that are left are "unsettled", and
the command fails.

## What ships

A file that a conversion consumed does not ship. Examples are the `.bin` file
and the images of a `.gltf` file.

Each project has one cache for the converted files, `.solidrt-data/assets/`.
The dev server, `sol test`, `sol render` and `sol pack` share it, and convert
only what changed. Thus, the models and the images that you test are the ones
that ship. A shader file is different: only a production build removes its
comments.

To write your own tool, read `agents/tools.md` of the CLI. To run a tool by
hand, refer to [sol tool](../tool/docs.md).
