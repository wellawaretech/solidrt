# sol init

{{ usage init }}

This command makes a new SolidRT project in a new folder. The usual way to run it is
`bun create solidrt <dir>`. That command runs `sol init`, and you install
nothing before it.

The folder must not exist. If it exists, the command stops and changes
nothing. Without a folder name, the command asks for one.

On an interactive terminal, the command shows a list of extensions: `router`,
`components`, `2d` and `3d`. Select the ones that you want. `--with` selects
them without the list, for example in a script:

```sh
bun create solidrt my-app --with router,components
```

Without `--with` and without an interactive terminal, the project gets only
`@solidrt/core`. To add an extension later, use `bun add`.

The command writes these files, and then installs the dependencies:

| Path | Content |
|---|---|
| `package.json` | The dependencies, the scripts, and the `solidrt` key |
| `tsconfig.json` | The TypeScript settings |
| `src/index.tsx` | The entry of the app. If you select `router` or `components`, it uses them |
| `tests/` | The first tests. Run them with `bun run test` |
| `assets/` | The icon of the app, `icon.svg` and `icon.png`. All files in this folder ship with the app |
| `AGENTS.md` | Notes for a coding agent |
| `.mcp.json` | The connection between Claude Code and the running app. Refer to [sol mcp](../mcp/docs.md) |
| `README.md` | The first steps and the scripts |
| `.gitignore` | The folders that git must ignore |

## Options

{{ options init }}

| Option | Description |
| --- | --- |
| `--with <names>` | The extensions of the new project, with commas between them: `router`, `components`, `2d`, `3d`. |
| `--runtime` | Adds a runtime of your own. Refer to [A project with its own runtime](#a-project-with-its-own-runtime). |

## A project with its own runtime

`--runtime` adds a runtime of your own to the project. Without a folder name,
it adds the runtime to the project in the current folder.

The runtime is in `runtime/`. It is a cargo project over lattice, with a
module to start from, `runtime:hello`. The types of the module are in
`runtime/types/`, and its test is in `tests/`. `package.json` names the
runtime as the runtime of the app. To build it, run `make -C runtime`. Refer to
[Build a custom runtime](/guides/custom-runtime/).
