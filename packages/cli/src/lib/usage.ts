import { CLI_VERSION } from "./project"

// What sol says about itself: the version, the usage, and the short hint a
// bare `sol`, an unknown command or a bad flag gets instead of the full usage
// (so an error line stays on screen).

export function printVersion() {
  console.log(CLI_VERSION)
}

// The banner is information, not the error: only the error line goes to
// stderr, and only an error fails the run.
export function hint(error?: string): never {
  if (error) console.error(error)
  console.log(`sol ${CLI_VERSION}\nRun sol --help for usage.`)
  process.exit(error ? 1 : 0)
}

export function printUsage() {
  console.log(USAGE)
}

const USAGE = `Usage: sol <command> [options] [file]

Commands:
  init [<dir>]           Scaffold a new SolidRT project into a new folder
                         (--runtime: with the app's own runtime, or added to the project here)
  run [file]             Start dev server + local solidrt-go client (--ios: in the iOS simulator)
  server [file]          Start dev server only
  client                 Start solidrt-go client only
  demo [<number>]        List the demos the CLI ships, or run one
  tool [<pkg>/<name>]    List the tools the installed packages ship, or run one
                         (installed: in node_modules here or in a folder above; everything
                         after the tool name is the tool's own arguments; a path ending in
                         .ts runs the project's own script the same way)
  assets                 Convert the project's assets/ as the app receives them, and list what
                         each file ships as (the dev server, test, render and pack run it themselves)
  console                Start the dev console: the dev servers on this machine and their clients
  android [file.apk]     Launch the client on a connected Android device, installing it where missing
                         (--apk: pack the app and install that instead; a packed APK: install and launch it)
  bundle [file]          Transpile TS/JS/TSX/JSX to JS or bytecode
                         (a prebuilt <name>.sol.js: compile it to bytecode)
  check [file]           Verify the app builds and typechecks, without writing anything
                         (no file: every examples/*/src/index.tsx, packages/*/examples/*.tsx,
                         packages/*/demos/src/*.tsx, tests/*.test.ts and the CLI's own commands)
  test [file]            Run the tests: every tests/*.test.ts under the current folder,
                         or under the given one, or the one given file
  render [file]          Replay a script (optional) and render frames for video generation
  pack [file]            Bundle + compile to a standalone executable (--apk, --ios: an Android or iOS app)
  mcp                    MCP server (stdio) exposing the running dev server to coding agents

Global options:
      --help             Print this usage and exit
      --version          Print the sol version and exit

init options:
      --with <names>     The extensions of the new project, separated by commas: router, components,
                         2d, 3d (default: ask on a terminal, else none)
      --runtime          The app's own runtime too: runtime/, a cargo project over lattice with a
                         starter module (runtime:hello), built with make -C runtime; with no <dir>,
                         added to the project in the current directory

run/server/bundle/pack/render: what the command works on
  sol run                In a project root (package.json): the project, entry from
                         "solidrt": { "entry" } (default src/index.tsx)
  sol run <file>         Outside a project: the file on its own (no assets, no isolates)
  sol run <file> --project   In a project root: the project, with this entry
  sol run <file> --file      In a project root: the file on its own, ignoring the project
  Packs and bundles land under dist/ in the current directory, render frames under renders/.
  One server per project or file; each keeps the port it had last time,
  else the first free one from 34884 up (see the startup line). Loopback only unless --lan.

run/server/demo options:
      --port <N>         Bind this port instead of the remembered/next free one
      --lan              Bind every interface and announce the LAN address (QR)
      --lan-control      With --lan: other computers can use the control API too (input, logs, debug
                         commands, shutdown); without it, only this computer can
      --no-discovery     With --lan: do not announce the server, so no Player lists it under Nearby
      --proxy-http       Route fetch calls through the dev server (HTTP cache enabled)
      --capture <file>   Record connected clients' key events to a script file
      --tunnel           Accept ticket-paired clients through the p2p tunnel
      --tunnel-addresses <auto|all>  The direct addresses the tunnel ticket carries: auto (default),
                         the default-route IPv4 only (every IPv4 without a default route); all, every
                         interface (when the default route is a VPN, or the client is on another of
                         this machine's networks)
      --stats            Show the debug stats overlay on every client (FPS, memory, frame timings)
      --raw-assets       Serve assets/ as it is: no tool converts a file (sol demo passes it)
      -- <args...>       Everything after -- reaches the app on every client (flux:process argv)

run options:
      --ios              Run the Player in the booted iOS simulator instead of a desktop window (on a
                         Mac); installed from the project's @solidrt/ios-arm64-sim target, which is
                         added first where missing
      --device <id>      With --ios: the booted simulator to use, by UDID prefix or name, when several are

run/client options:
      --size <WxH>       Window size in logical points (default: the project's windowSize, else 1280x720)
      --data-root <dir>  Client data root (default: ~/.solidrt/clients)
  -c, --client <N>       Client number: its own data tree under the data root (default: 0)

client options:
  (no flags)             Connect to the dev server of the project (or file) in the current directory
      --port <N>         Connect to the local dev server on this port
      --server <host:port>  Connect to a dev server at this address

android options:
  (no flags)             Launch the client, pointed at the dev server of the project (or file) in the
                         current directory (the server must run with --lan, or be reached from an emulator);
                         installed from the project's @solidrt/android-<abi> target where missing,
                         and offered as an update where the project's package carries another version
                         (the first time, a picker asks which Android targets the project adds)
  <file.apk>             Install a packed APK (sol pack --apk) and launch it, nothing dev-flavored
      --apk              Pack the app (sol pack --apk), then install and launch on each device the APK
                         built for its ABI
      --install          Reinstall the client first, even when it is current
      --restart          Force-stop and relaunch the installed client at the dev server, a true cold
                         start (a reload only swaps the engine); never installs or updates it
      --force            Where the installed app blocks the install (signed with another key, or newer),
                         uninstall it without asking; this clears its data
      --port <N>         Point it at the local dev server on this port
      --device <serial>  Target a specific adb device by serial or unique prefix
      --env NAME=value   Set this in the launched client's environment (repeatable): the runtime's
                         knobs, such as SOLIDRT_CADENCE_HOLD=off for a measurement
      --census           Read the compositor's present census for the client on screen instead of launching:
                         present intervals in refreshes and the per-frame GPU span (frameReady minus queue)
      --clear            With --census: clear the compositor's history first
      --seconds <N>      With --census: wait this long (drive the app meanwhile) before reading
      --layer <name>     With --census: the SurfaceFlinger layer (substring; default: the client's SurfaceView)
      --json             With --census: print the summary as JSON

mcp options:
      --port <N>         Attach to the dev server on this port (default: resolve by project)

bundle options:
  -f, --flux             Bundle for the bare Flux runtime, without SolidJS (entry must be .ts|.js)
  -d, --dev              Use development build of SolidJS (default: production)
  -m, --minify           Minify the output
      --compile          Compile to bytecode
  -o, --output <dir>     Output directory (default: dist/bundle; for a prebuilt
                         .sol.js, its own directory)
      --stdout           Write bundle to stdout
      --json             Write the bundle, its manifest and its isolates as one JSON object
                         to stdout (the dev server's rebuild)

assets options:
  -d, --dev              Convert for the dev profile: a production-only tool (cli/strip-glsl)
                         does not run (default: production)
  -o, --output <dir>     Also write the built tree to <dir>/assets/ (a missing or empty
                         folder, or the output of an earlier run)
      --json             Write the built tree as one JSON object to stdout (the listing goes
                         to stderr)

test options:
      --filter <text>    Run only the tests whose name contains this text
      --seed <n>         Run the tests on another Math.random sequence (default: 0)
      --only <flux|app>  Run one layer: the flux tests, or the app tests (the dev client)
      --durations        List every test with the time it took
      -- <args...>       Everything after -- reaches the test files (flux:process argv)

console options:
      -- <args...>       Everything after -- reaches the console (flux:process argv)

pack options:
      --folder           Write the flat app folder (runner + manifest + bundle + assets)
                         instead of the single-file executable
      --app              Write the app alone as one <name>.solapp (manifest + bundle + assets,
                         no runner), for a runner to load: solidrt <file>.solapp
      --apk              Patch the app into installable Android APKs, one per installed target
                         (dist/<name>-<abi>.apk; id, label, icon, version, payload; no Android SDK
                         needed; base: the target's runner APK; the first time, a picker asks
                         which targets the project adds)
      --ios --simulator  Write the app as an iOS app bundle for the simulator (dist/<name>.app; on a
                         Mac; id, name, version, icon, payload; signed ad hoc; base: the runner of
                         the project's @solidrt/ios-arm64-sim target, added first where missing)
  -f, --flux             Pack for the bare Flux runtime instead of SolidRT (entry must be .ts|.js)
  -m, --minify           Minify the output
  -o, --output <name>    Output filename (default: dist/<appId last segment>)

render options:
      --script <file>    Script file to replay (default: no scripted input)
      --link <link>      Start the app at a link (env.launchLink; a router renders that screen)
      --fps <N>          Frames per second (default: 60)
      --duration <N>     Duration in seconds, fractions allowed (default: 1)
      --size <WxH>       Frame size in physical pixels (default: 1280x720)
      --settle           Run the app to rest (loads landed, transitions played out) before the first frame
      --strict           Fail the render when the app logs an error (a contained error included)
      --seed <n>         Render on another Math.random sequence (default: 0)
  -o, --output <dir>     Where frames land (frame-NNNNNN.png): a missing or empty directory
                         (default: a new renders/<app>-<YYYY-MM-DD-HHMMSS>/ per render)
      --data-root <dir>  Client data root (default: ~/.solidrt/clients)
  -c, --client <N>       Client number: the app's sandbox under that client's tree (default: 0)
      -- <args...>       Everything after -- is passed to the app (flux:process argv)`
