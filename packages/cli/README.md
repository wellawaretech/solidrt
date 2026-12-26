# @solidrt/cli

This package contains the developer tools for SolidRT. `sol` is one
command-line tool for the full cycle of a `@solidrt/core` application: make a
project, develop it, inspect it and ship it. The package also ships a console
with a graphical interface (`sol console`), which is itself a SolidRT app.

> LLM agents: `AGENTS.md` in this package is a dense, self-contained quickstart.

You need Bun only for development. An app runs on the `flux` runtime that
ships with it.

Start a command with `bun run sol <command>`. A new project has scripts for
the usual commands: `bun run dev` and `bun run android` for the daily work,
and also `server`, `client`, `pack`, `check` and `test`.

## Commands

| Command | |
| --- | --- |
| [`sol init <dir>`](src/init/docs.md) | make a new project in a new folder |
| [`sol run [file]`](src/server/docs.md) | dev server + local client window |
| [`sol server [file]`](src/server/docs.md) | dev server only |
| [`sol client`](src/client/docs.md) | client only, attached to the dev server of the project |
| [`sol android`](src/android/docs.md) | install and launch the client on a connected Android device |
| [`sol demo [n]`](src/demo/docs.md) | list the demos that the CLI ships, or run one |
| [`sol console`](src/console/docs.md) | start the dev console: the dev servers on this machine and their clients |
| [`sol check [file]`](src/check/docs.md) | build and typecheck, and write nothing |
| [`sol test [file]`](src/test/docs.md) | run the tests (tests/*.test.ts) on the flux runtime |
| [`sol bundle [file]`](src/bundle/docs.md) | transpile to JS or bytecode (dist/bundle/) |
| [`sol assets`](src/assets/docs.md) | convert the files in assets/ as the app receives them, and list what each file ships as |
| [`sol tool [name]`](src/tool/docs.md) | list the tools that the installed packages ship, or run one |
| [`sol render [file]`](src/render/docs.md) | render frames offscreen, with a recorded script if you have one |
| [`sol pack [file]`](src/pack/docs.md) | bundle + compile to a standalone executable (experimental) |
| [`sol mcp`](src/mcp/docs.md) | MCP server (stdio) that gives agents access to the running dev server |

`sol --help` lists all the commands and options. `sol --version` prints the
version.

To work on a project, run `sol` from the project root. The entry of the
project is `solidrt.entry` in package.json. The default is `src/index.tsx`.

To work on one file on its own, give the file. In a project root, `run`,
`server`, `bundle`, `pack` and `render` also need one of these flags with a
file:

- `--file` uses the file on its own and ignores the project.
- `--project` uses the project, with the file as its entry.

## Develop

```sh
sol run
```

This command starts the dev server and a local client window. The server
sends the bundle to all connected clients. Thus, one server can drive a
desktop window and a phone at the same time. The clients get an edit when you
save it, or when an agent calls the MCP `reload` tool.

You can also start the server and the client separately:

```sh
sol server                        # server only
sol client                        # client only, the project's server (from its root)
sol client --server 192.168.1.5:34884  # client only, pointed at that address
sol android                       # install and launch on a connected device
```

## Inspect

```sh
sol mcp
```

This command gives a coding agent access to the running app:

- The logs, the stats and the live render tree.
- Screenshots and the GPU resources.
- Input injection.
- Control of the app time.
- Reload.
- The debug commands of the app itself.

A new project contains an `.mcp.json`. Thus, Claude Code attaches with no
setup.

## Record and replay

```sh
sol run --capture session.json
sol render --script session.json --fps 60 --duration 5
```

`--capture` records the key events of the connected clients in a script.
`render` replays the script without a window and writes the frames. Use this to
make a bug report that others can reproduce, or to make a video of an
interaction.

## Ship

```sh
sol check .                # build and typecheck every entry, no build output
sol test                   # run every tests/*.test.ts on the flux runtime
sol bundle                 # transpile to JS or bytecode
sol pack                   # standalone executable (experimental)
```

`sol bundle --flux` and `sol pack --flux` make a program for the Flux runtime
alone, and not a SolidRT app. Use them for scripts and servers with no UI.

## Layout

`src/` has one folder for each command. The name of the folder tells you what
it does.

| Folder | Content |
| --- | --- |
| `src/server/` | The dev server. It is a flux script with its own tsconfig. It does not use `bun` when it runs. |
| `src/stage/` | The asset stage. It is a flux module with its own tsconfig. The dev server and `sol assets` run it. |
| the other command folders | They run on bun. |
| `src/ios/` | The iOS simulator code that `sol run`, `sol server` and `sol pack` use. |
| `tools/` | The tools of the CLI itself (`cli/strip-glsl`). |
| `src/lib/` | The code that the bun commands share. |
| `src/types/` | The contracts between the two runtimes. They contain types only. |

Each command folder has its `docs.md` (this site). The details that agents
need are in `agents/` at the package root, as in the other packages.
