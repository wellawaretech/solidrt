# sol run and sol server

`run` is the everyday command: it starts the dev server and a local client
window together, and it is what `bun run dev` calls in a scaffolded project.
The server outlives the client: closing (or killing) a wedged client keeps
the server up, and `sol client` reattaches a new one.

{{ usage run }}

Run from the project root to serve the project (the entry is
`solidrt.entry` in package.json, default `src/index.tsx`); `sol run <file>`
serves a single file outside a project. In a project root a file argument
is ambiguous, so it takes `--project` (the project, with this entry) or
`--file` (the file alone). Nothing searches upward for a package.json.
The local client opens at the project's `solidrt.windowSize`. Give
`--size` to use a different size.

On a Mac with Xcode, `--ios` runs the app in the iOS simulator in place of
the desktop window (a preview). Boot a simulator first, in the Simulator app
or with `xcrun simctl boot "<name>"`. The command makes the Player's app
bundle from the project's `@solidrt/ios-arm64-sim` dev dependency, installs
it in the booted simulator and starts it at the server. A project without
that dependency is asked to add it, as `sol android` asks for the Android
targets. With several simulators booted, `--device` picks one by its UDID
(or a prefix of it) or its name. The simulator shares the Mac's network, so
the server needs no `--lan`. The Player's output shows in the terminal, and
stopping the server stops the Player. A project with its own runtime gets
its own Player when the runtime is built for the simulator (`make -C
runtime ios-client`): it installs as `<appId>.player`, beside the stock
Player. An app that imports a module of its runtime needs that build.

The server pushes the bundle to every connected client, so one server can
drive a desktop window and a phone at the same time. A save reaches them on
its own: the server watches every file the running bundle was built from
(the app's modules, the dependencies it bundles in, inlined files,
package.json and tsconfig.json) plus the `assets/` tree, so a file the app
does not import never triggers a rebuild, while an edit to a workspace
package it does import does. A coding agent pauses this while it edits
(`pause_watch`) and pushes with the MCP `reload` tool instead.

The server converts what is under `assets/` as every build does
([sol assets](../assets/docs.md)): the app names the source and receives
the converted file under that path. A source converted before is served
in its earlier form while it converts again, and a second push follows; a
source never converted holds the first push until it is. `--raw-assets`
serves `assets/` as it is.

`server` is the same without the local client, for clients on other devices
(see [sol client](../client/docs.md)):

{{ usage server }}

One server per project or file. It keeps the port it had last time, else
takes the first free one from 34884 up, and prints it, so projects run side
by side without any numbering; `--port N` pins it. Loopback only unless
`--lan`, which is what phones and other devices need; `--tunnel` accepts
clients over a peer-to-peer connection instead, with no network setup.
Its ticket carries the IPv4 address of the default-route interface only
(every IPv4 address on a machine without a default route);
`--tunnel-addresses all` writes every interface's address, for a client
on another of this machine's networks or a default route through a VPN.
`--proxy-http` routes the app's `fetch` calls through the dev server, cached
in `.solidrt-data/http-cache.db` in the project root (delete the file to
clear), for clients on other devices that need your machine's data.
`-- <args>` hands the app its own arguments (`flux:process` argv) on every
client.

Dev state lives in `~/.solidrt/`: `servers/<key hash>/` holds each server's
registry record, remembered port and tunnel key; `clients/client<N>/` the
data tree of a locally spawned client (`-c <N>` picks it, default 0;
storage is per app inside a tree, so two projects share client 0).

With a terminal on stdin, `run` and `server` take commands at the `sol>`
prompt: `reload` and `stop` (every client, or the ids `list` prints),
`load <file>` (switch the entry, same rules as the MCP `load` tool),
`whoami` (reprint the address and its QR, or the tunnel ticket),
`stats`, `watch on|off` (reload on save), `mute on|off` (the user's own
input on the clients), `quit`. Tab completes commands and `load` paths,
Up/Down recall earlier lines, Ctrl-C (or Ctrl-D on an empty line) quits.
Without a terminal (a supervisor, the console, a background `&`) the
server runs without the prompt and stops on a signal.

Every stop takes one path: `quit`, Ctrl-C, SIGINT, SIGTERM or SIGHUP (on
Windows, Ctrl-C), or `POST /__control__/shutdown`. The server removes its
registry record and stops its local client. It also stops each process
below the client, the processes that the app started included. It gives
its open connections 1.5 seconds to end, and drops the connections that
are still open after that, with a log line. Then it stops each process
that still runs below it, with a log line, and exits. All of this ends
within 4 seconds: a stop that takes longer is cut, and the server exits
with code 1. `run` and `server` wait 6 seconds for the server after a
signal. If the server still runs then, they kill it and every process
below it.

Started with `nohup` (SIGHUP ignored), `run` and `server` keep SIGHUP
ignored: a hangup does not stop the server, and the server says so when it
starts. Stop it with `quit`, a different signal, or the control API.
