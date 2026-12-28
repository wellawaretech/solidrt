# sol run and sol server

`sol run` is the command for the daily work. It starts the dev server and a
local client window together. In a new project, `bun run dev` calls it.

The server does not stop when the client stops. If a client does not respond,
close it or kill it. The server continues to run, and `sol client` attaches a
new client.

{{ usage run }}

## Options

These options are for `sol run` and `sol server`:

{{ options run server }}

| Option | Description |
| --- | --- |
| `--port <N>` | The port of the server. Refer to [Ports and networks](#ports-and-networks). |
| `--lan` | Lets other devices on your network connect. The terminal shows the address as a QR code, and the Player lists the server under "Nearby". |
| `--lan-control` | With `--lan`: lets other computers use the control API too. Refer to [The control API](#the-control-api). |
| `--no-discovery` | With `--lan`: does not announce the server on the network. The Player does not list it. |
| `--tunnel` | Lets clients with the ticket of the server connect. They must be able to reach an address in the ticket. |
| `--tunnel-addresses <auto\|all>` | The addresses in the ticket of `--tunnel`. The default is `auto`, the address of the default route. |
| `--proxy-http` | Sends the `fetch` calls of the app through the dev server, which caches the responses. |
| `--capture <file>` | Records the key events of the clients in a script, for [sol render](../render/docs.md). |
| `--stats` | Shows the stats overlay on every client: the frame rate, the memory and the frame times. |
| `--raw-assets` | Serves the files in `assets/` without a conversion. |
| `--project` | Uses the file as the entry of the project in the current folder. |
| `--file` | Uses the file alone and ignores the project in the current folder. |
| `-- <args...>` | Everything after `--` goes to the app on every client as its arguments. |

These options are for `sol run` only, because they are for its client:

{{ options run }}

| Option | Description |
| --- | --- |
| `--size <WxH>` | The size of the window in logical points. The default is the `windowSize` of the project, or 1280x720. |
| `-c, --client <N>` | The client number. Each number has its own data. The default is 0. |
| `--data-root <dir>` | The folder with the data of the local clients. The default is `~/.solidrt/clients`. |
| `--ios` | Runs the app in the iOS simulator. Refer to [The iOS simulator](#the-ios-simulator). |
| `--device <id>` | Selects the simulator for `--ios`, when more than one runs. |

With `--ios`, you cannot use `--size`, `--client` and `--data-root`.

## What the server serves

To serve the project, run the command from the project root. The entry is
`solidrt.entry` in package.json. The default is `src/index.tsx`.

To serve one file outside a project, run `sol run <file>`. In a project root, a
file argument can have two meanings. Thus, you must add `--project` or `--file`,
and not both.

The command does not look in the folders above for a package.json.

The local client opens at the `solidrt.windowSize` of the project. To use a
different size, give `--size`.

## The iOS simulator

On a Mac with Xcode, `--ios` runs the app in the iOS simulator and not in a
desktop window. This is a preview.

Start a simulator first. Use the Simulator app, or
`xcrun simctl boot "<name>"`. Then the command does these steps:

1. It makes the app bundle of the Player from the dev dependency
   `@solidrt/ios-arm64-sim` of the project.
2. It installs the bundle in the simulator that runs.
3. It starts the Player, which connects to the server.

If the project does not have the dependency, the command asks if it must add
it. `sol android` does the same for the Android targets.

If more than one simulator runs, use `--device` to select one. Give its name,
its UDID, or the first characters of its UDID.

The simulator uses the network of the Mac, so the server does not need `--lan`.
The terminal shows the output of the Player. When you stop the server, the
Player stops too.

A project with its own runtime can have its own Player. Build the runtime for
the simulator first, with `make -C runtime ios-client`. Without that build, the
project gets the standard Player. The Player of the project has the id
`<appId>.player`, and is installed next to the standard Player. An app that
imports a module of its own runtime needs this build.

## Reload on save

The server sends the bundle to every connected client. Thus, one server can
drive a desktop window and a phone at the same time.

When you save a file, the server sends the change to the clients. The server
watches these files:

- Every file that the running bundle was built from: the modules of the app,
  the dependencies in the bundle, the inlined files, package.json and
  tsconfig.json.
- All the files in `assets/`.

Thus, a file that the app does not import never starts a build. A change in a
workspace package that the app imports starts one.

A coding agent can pause this while it edits (`pause_watch`). It then sends the
changes with the MCP tool `reload`.

## Assets

The server converts the files in `assets/` in the same way as every build.
Refer to [sol assets](../assets/docs.md). The app names the source file, and
receives the converted file under that path.

- **A source that was converted before.** The server serves the earlier result
  while it converts the source again. Then it sends the app to the clients a
  second time.
- **A source that was never converted.** The server waits for the conversion
  before it sends the app for the first time.

`--raw-assets` serves the files in `assets/` as they are.

## The server without a client

`sol server` is the same command without the local client. Use it for clients
on other devices. Refer to [sol client](../client/docs.md).

{{ usage server }}

## Ports and networks

Each project or file has one server. The server uses the same port as the last
time. If it has no earlier port, it takes the first free port from 34884 up. It
prints the port. Thus, you can run more than one project at the same time and
do not have to select ports. `--port N` sets the port.

| Option | Who can connect |
| --- | --- |
| no option | clients on this computer only |
| `--lan` | also phones and other devices on your network |
| `--tunnel` | also clients that have the ticket of the server, over a peer-to-peer connection with no network setup |

With `--lan`, the server also announces itself on the network. The Player then
lists it on its Connect screen, under "Nearby", with the name of the project,
the name of the computer and the address. Press it to connect. Thus, you do not
have to type the address or scan the QR code. The Player does not connect
without a press. If the server is not in the list, the network possibly does not
let devices find each other. Then use the address. A Linux computer must run
Avahi to announce the server. `--no-discovery` stops the announcement.

The ticket of `--tunnel` contains only the IPv4 address of the interface with
the default route. On a computer without a default route, it contains every IPv4
address. `--tunnel-addresses all` puts the addresses of all the interfaces in
the ticket. Use it in these cases:

- The client is on a different network of this computer.
- The default route goes through a VPN.

`--proxy-http` sends the `fetch` calls of the app through the dev server. Use
it for clients on other devices that need data that your computer can reach.
The server keeps the responses in `.solidrt-data/http-cache.db` in the project
root. To clear this cache, delete the file.

`-- <args>` gives the app its own arguments on every client. The app reads them
as `flux:process` argv.

## The control API

The control API (`/__control__/`) drives the app and the server. It can read
the logs, send input, call a debug command and stop the server. The MCP tools,
the console and the `sol` commands use it.

The server answers a control request only if the request comes from the same
computer. It refuses all other control requests with status 403. This rule also
applies with `--lan` and `--tunnel`. Phones and other devices can still connect
and run the app, because a client does not use the control API.

To drive the server from a different computer, for example with `sol console`,
start it with `--lan --lan-control`. Then every device on your network can drive
the server. Use this option only on a network that you trust. A client that
connects through `--tunnel` cannot use the control API, also with this option.

## Where the state is

The development state is in `~/.solidrt/`:

| Folder | Content |
| --- | --- |
| `servers/<key hash>/` | the registry record, the last port and the tunnel key of one server |
| `clients/client<N>/` | the data of a local client |

`--client <N>` selects the client number. In the folder of a
client, each app has its own storage. Thus, two projects can use client 0.

## The prompt

When you run `sol run` or `sol server` in a terminal, you can give commands at
the `sol>` prompt:

| Command | Effect |
| --- | --- |
| `load <file>` | change the entry, with the same rules as the MCP tool `load` |
| `reload [id...]` | build the app again and send it to every client. The clients that you name get it a second time. |
| `stop [id...]` | stop the app on every client, or on the clients that you name |
| `list` | print the connected clients with their ids |
| `whoami` | print the address and its QR code again, or the tunnel ticket |
| `stats`, `stats on`, `stats off` | show or hide the stats overlay. Without `on` or `off`, the command changes the current state. |
| `watch on`, `watch off` | start or stop the reload on save |
| `mute on`, `mute off` | with `on`, the clients ignore the input of the user |
| `help` | print the commands |
| `quit` | stop the server |

| Key | Effect |
| --- | --- |
| Tab | completes a command, or a path for `load` |
| Up, Down | show the earlier lines |
| Ctrl-C | stops the server |
| Ctrl-D on an empty line | stops the server |

Without a terminal, the server has no prompt and stops on a signal. Examples
are a supervisor, the console, or a start in the background with `&`.

## How the server stops

All of these stop the server in the same way:

- `quit` or Ctrl-C.
- The signals SIGINT, SIGTERM and SIGHUP. On Windows, only Ctrl-C.
- `POST /__control__/shutdown`.

The server then does these steps:

1. It removes its registry record.
2. It stops its local client, and each process below the client. This includes
   the processes that the app started.
3. It gives its open connections 1.5 seconds to end. Then it drops the
   connections that are still open, and writes a log line.
4. It stops each process below it that still runs, and writes a log line.
5. It exits.

All of this ends within 4 seconds. If a stop takes longer, the server ends it
and exits with code 1.

After a signal, `run` and `server` wait 6 seconds for the server. If the server
still runs then, they kill it and every process below it.

If you start `run` or `server` with `nohup`, SIGHUP is ignored. A hangup then
does not stop the server. The server tells you this when it starts. To stop it,
use `quit`, a different signal, or the control API.
