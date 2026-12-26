# sol tool

{{ usage tool }}

This command runs a tool, or lists the installed tools.

A tool is a script that runs on your computer, not in the app. Most tools
convert a file into the format of the runtime. For example, `3d/model`
converts a glTF model. The packages of SolidRT ship tools, and a project can
have its own.

You do not need this command to convert your assets. The dev server and each
build run the correct tool for the files in `assets/`. Refer to
[sol assets](../assets/docs.md). Use `sol tool` to run a tool by hand, with
your own arguments.

```sh
sol tool                                  # list the installed tools
sol tool 3d/model --help                  # the usage of one tool
sol tool ./scripts/bake.ts out.json       # a script of the project
```

The tool gets all the arguments after its name, without a change. `sol` does
not know what a tool does. Each tool prints its own usage. The tool runs in
the current folder, and `sol tool` exits with the exit code of the tool.

## Installed tools

An installed tool is a file in the `tools/` folder of an `@solidrt` package:
`node_modules/@solidrt/<package>/tools/<name>.ts`. Its name is
`<package>/<name>`.

`sol tool` looks in the `node_modules` of the current folder, and then in each
folder above it. It takes a package from the nearest folder that has it. This
is the same copy that an `import` in the project gets.

These are the tools of the SolidRT packages:

| Tool | Package | What it converts |
| --- | --- | --- |
| `2d/atlas` | `@solidrt/2d` | the map of a sprite sheet into a frame table |
| `2d/skeleton` | `@solidrt/2d` | a `.skeleton.json` file into a `.sol2s` skeleton |
| `3d/model` | `@solidrt/3d` | a `.glb` or `.gltf` file into a `.sol3m` model |
| `3d/splat` | `@solidrt/3d` | a `.ply`, `.splat` or `.spz` file into a `.sol3s` splat cloud |
| `3d/environment` | `@solidrt/3d` | an `.hdr` file into a `.sol3e` environment |
| `cli/strip-glsl` | `@solidrt/cli` | a shader file into the same shader without comments |

`2d/atlas` has no default pattern. In `assets/`, it runs only through a rule in
`solidrt.assets`.

When no installed package has a tool, the command prints an error and exits
with code 1. It does the same for a name that does not exist.

## A script of the project

A name that ends in `.ts` is a path to a script, not the name of a tool.
Keep these scripts in the `scripts/` folder, not in `src/` or `tests/`. A bun
script in `src/` or `tests/` gives the app code the type of a global
`process`. The app does not have this global when it runs.

The name of the file selects the runtime of the script. This rule also applies
to an installed tool:

| File name | Runtime |
| --- | --- |
| `<name>.ts` | bun |
| `<name>.flux.ts` | the `flux` binary. Use it for a tool that needs a module of the runtime, for example the texture encoder of `flux:image`. |

The suffix is not part of the name of an installed tool: `model.flux.ts` is
`3d/model`.

The CLI's `agents/tools.md` tells you how to write a tool, and how to make the
dev server and the builds run it on your assets.
