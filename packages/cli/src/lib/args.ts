import { existsSync, statSync } from "node:fs"
import { parseArgs } from "node:util"
import { resolve } from "node:path"
import { clientsRoot } from "./dev-dir"
import { hint } from "./usage"

// Everything after a bare "--" is the app's argument vector, kept out of
// parseArgs (which would fold it into positionals) and forwarded verbatim to
// the runner, where it becomes flux:process argv. sol's own flags may follow
// the source file, so the separator is required.
let rawArgs = process.argv.slice(2)
let appArgsSep = rawArgs.indexOf("--")
export let appArgs = appArgsSep === -1 ? [] : rawArgs.slice(appArgsSep + 1)

// `sol tool <package>/<name> ...` (or `sol tool <path>.ts ...`): everything
// after the tool name belongs to the tool (its own flags, its own usage), so
// only the command and the tool name go through parseArgs and the rest is
// forwarded verbatim (tool/main.ts).
let isTool = rawArgs[0] === "tool"
export let toolArgs = isTool ? rawArgs.slice(2) : []

// A parse failure (unknown flag, missing value) is a usage error, not a
// crash: the parser's first sentence names it, the hint says where to look.
function parse() {
  try {
    return parseArgs({
      args: isTool ? rawArgs.slice(0, 2) : appArgsSep === -1 ? rawArgs : rawArgs.slice(0, appArgsSep),
      options: OPTIONS,
      allowPositionals: true,
    })
  } catch (e: any) {
    hint(String(e?.message ?? e).split(". ")[0])
  }
}

const OPTIONS = {
    help: { type: "boolean", default: false },
    version: { type: "boolean", default: false },
    dev: { type: "boolean", short: "d", default: false },
    minify: { type: "boolean", short: "m", default: false },
    compile: { type: "boolean", default: false },
    flux: { type: "boolean", short: "f", default: false },
    file: { type: "boolean", default: false },
    project: { type: "boolean", default: false },
    lan: { type: "boolean", default: false },
    "lan-control": { type: "boolean", default: false },
    "no-discovery": { type: "boolean", default: false },
    folder: { type: "boolean", default: false },
    app: { type: "boolean", default: false },
    apk: { type: "boolean", default: false },
    stdout: { type: "boolean", default: false },
    json: { type: "boolean", default: false },
    output: { type: "string", short: "o" },
    "proxy-http": { type: "boolean", default: false },
    fps: { type: "string" },
    duration: { type: "string" },
    size: { type: "string" },
    script: { type: "string" },
    link: { type: "string" },
    capture: { type: "string" },
    tunnel: { type: "boolean", default: false },
    "tunnel-addresses": { type: "string" },
    stats: { type: "boolean", default: false },
    "data-root": { type: "string" },
    client: { type: "string", short: "c" },
    server: { type: "string" },
    port: { type: "string" },
    device: { type: "string" },
    ios: { type: "boolean", default: false },
    simulator: { type: "boolean", default: false },
    env: { type: "string", multiple: true },
    install: { type: "boolean" },
    restart: { type: "boolean", default: false },
    force: { type: "boolean", default: false },
    census: { type: "boolean", default: false },
    layer: { type: "string" },
    clear: { type: "boolean", default: false },
    seconds: { type: "string" },
    filter: { type: "string" },
    seed: { type: "string" },
    only: { type: "string" },
    durations: { type: "boolean", default: false },
    settle: { type: "boolean", default: false },
    strict: { type: "boolean", default: false },
    runtime: { type: "boolean", default: false },
    with: { type: "string" },
    prepare: { type: "string" },
    "raw-assets": { type: "boolean", default: false },
    "assets-json": { type: "string" },
} as const

export let { values, positionals } = parse()

// An explicit --port: the dev server binds it (run, server), or the caller
// picks the server on it (client, mcp). Without it the server binds its
// remembered port or a free one, and callers resolve by project (mode.ts,
// registry.ts).
function resolvePort(): number | undefined {
  let raw = values.port
  if (raw === undefined) return undefined
  let port = Number(raw)
  if (!/^\d+$/.test(raw) || port < 1 || port > 65535) {
    console.error(`Invalid --port value "${raw}": expected a port number between 1 and 65535`)
    process.exit(1)
  }
  return port
}
export let port = resolvePort()

// The values --tunnel-addresses takes (flux:p2p ticket's `addresses`).
// Checked here so sol prints one line; the server checks it again for a
// direct flux run (src/server/args.ts).
const TUNNEL_ADDRESSES = ["auto", "all"]

function checkTunnelAddresses() {
  let raw = values["tunnel-addresses"]
  if (raw === undefined) return
  if (!TUNNEL_ADDRESSES.includes(raw)) {
    console.error(`Invalid --tunnel-addresses value "${raw}": expected ${TUNNEL_ADDRESSES.join(" or ")}`)
    process.exit(1)
  }
  if (!values.tunnel) {
    console.error("--tunnel-addresses needs --tunnel")
    process.exit(1)
  }
}
checkTunnelAddresses()

// Storage flags for a locally spawned client. Dev client trees live in
// ~/.solidrt/clients/client<M>/, reached through --data-root so the client
// runtime keeps its single pref-path default rule (see lattice/src/storage.rs
// and okf/backlog/cli-flux-migration.md); an explicit --data-root wins.
// Storage is per app under a tree, so two projects share client 0 without
// colliding; only two clients of the same app need distinct slots. Roots are
// passed absolute because the client chdirs into its app sandbox at startup.
export function clientStorageArgs(): string[] {
  let root = values["data-root"]
  let args = ["--data-root", root ? resolve(root) : clientsRoot()]
  let client = values.client ?? "0"
  if (!/^\d+$/.test(client)) {
    console.error(`Invalid --client value "${client}": expected a non-negative integer`)
    process.exit(1)
  }
  args.push("--client", client)
  return args
}

export let command = positionals[0]
export let source = positionals[1]
// Every path after the command, for a command that takes any number of
// them (`sol test a.test.ts b.test.ts`); the rest read `source` alone.
export let sources = positionals.slice(1)
export let isTsx = source?.endsWith(".tsx") || source?.endsWith(".jsx")
export let isPrebuilt = source?.endsWith(".sol.js") || source?.endsWith(".fluxbc")
// A .sol.js also ends with .js: prebuilt wins, or the server would re-bundle
// a prebuilt bundle as source and skip the prebuilt load path.
export let isTs = (source?.endsWith(".ts") || source?.endsWith(".js")) && !isPrebuilt
export let isSource = isTsx || isTs

function usage(line: string): never {
  console.error("Usage: " + line)
  process.exit(1)
}

// Per-command argument requirements. Called once before dispatch. The app
// commands take an optional entry: none means the project at the cwd
// (mode.ts decides, and reports a missing or wrong entry itself).
export function validateArgs() {
  switch (command) {
    case "bundle":
      // A prebuilt .sol.js compiles to bytecode (bundle.ts); a .fluxbc
      // already is bytecode, so there is nothing to do with it.
      if (values.flux) {
        if (!source || !isTs) usage("sol bundle --flux [options] <entry.[ts|js]>")
      } else if (source && !isSource && !source.endsWith(".sol.js")) {
        usage("sol bundle [options] [entry.[tsx|jsx|ts|js|sol.js]]")
      }
      break
    case "android":
      // A packed APK to install and launch, or --apk to pack one first;
      // flagless/--install/--census drive the dev client, so mixing the two
      // is a contradiction.
      if (source && !source.endsWith(".apk")) usage("sol android [<file.apk>]")
      if (source && (values.install || values.apk)) {
        usage("sol android <file.apk>  (--install and --apk install what they build; a given APK installs as it is)")
      }
      if (values.apk && (values.install || values.census)) {
        usage("sol android --apk  (--apk installs the packed app; --install and --census are for the dev client)")
      }
      // --restart only relaunches the installed client, so it installs,
      // packs and reads nothing.
      if (values.restart && (source || values.apk || values.install || values.force || values.census)) {
        usage("sol android --restart  (--restart relaunches the installed client; it takes no APK, --apk, --install, --force or --census)")
      }
      break
    case "check":
      // An entry file, or a folder whose entries are discovered (check.ts).
      if (source && !isSource && !(existsSync(source) && statSync(source).isDirectory())) {
        usage("sol check [entry.[tsx|jsx|ts|js] | folder]")
      }
      break
    case "test":
      // Test files, or folders whose tests/ folders are searched (test/main.ts), any number of them.
      for (let path of sources) {
        if (!/\.test\.tsx?$/.test(path) && !(existsSync(path) && statSync(path).isDirectory())) {
          usage("sol test [file.test.[ts|tsx] | folder]...")
        }
      }
      break
    case "demo":
      // A number from the printed list, or the qualified name beside it.
      if (source && !/^\d+$/.test(source) && !/^[\w.-]+\/[\w.-]+$/.test(source)) {
        usage("sol demo [<number> | <package>/<demo>]")
      }
      break
    case "render":
      if (source && !isTsx) usage("sol render [entry.[tsx|jsx]]")
      break
    case "pack":
      if (values.flux) {
        if (!source || !isTs) usage("sol pack --flux [options] <entry.[ts|js]>")
      } else if (source && !isSource) {
        usage("sol pack [options] [entry.[tsx|jsx|ts|js]]")
      }
      break
  }

  // The commands that start a dev server; `demo` resolves its own project.
  let serves = command === "run" || command === "server" || command === "demo"
  // The commands that work on a project or a file (mode.ts).
  let onApp = command === "run" || command === "server" || command === "bundle" || command === "pack" || command === "render"
  // --folder, --app and --apk pick a pack output shape; `android --apk`
  // packs and installs the APKs.
  if ((values.folder || values.app) && command !== "pack") {
    usage("sol pack --folder|--app  (--folder and --app are only valid with the pack command)")
  }
  if (values.apk && command !== "pack" && command !== "android") {
    usage("sol <pack|android> --apk  (--apk is only valid with the pack and android commands)")
  }
  if (values.force && command !== "android") {
    usage("sol android --force  (--force is only valid with the android command)")
  }
  if ([values.folder, values.app, values.apk, command === "pack" && values.ios].filter(Boolean).length > 1) {
    usage("sol pack --folder|--app|--apk|--ios  (--folder, --app, --apk and --ios exclude each other)")
  }
  // --install is the android command's APK install step.
  if (values.install && command !== "android") {
    usage("sol android --install  (--install is only valid with the android command)")
  }
  // --ios runs the Player in a booted iOS simulator in place of the local
  // client (ios/simulator.ts), so the desktop client's flags have nothing
  // to act on; with pack it packs an iOS app (--simulator: for the
  // simulator).
  if (values.ios && command !== "run" && command !== "pack") {
    usage("sol <run|pack> --ios  (--ios is only valid with the run and pack commands)")
  }
  if (command === "run" && values.ios && (values.size || values["data-root"] || values.client)) {
    usage("sol run --ios  (--size, --data-root and --client are for the desktop client)")
  }
  if (values.simulator && !(command === "pack" && values.ios)) {
    usage("sol pack --ios --simulator  (--simulator is only valid with pack --ios)")
  }
  // --device picks the adb device `android` installs on, or the booted
  // simulator `run --ios` installs on.
  if (values.device && command !== "android" && !(command === "run" && values.ios)) {
    usage("sol android|run --ios --device <id>  (--device is only valid with the android command and run --ios)")
  }
  // --restart cold-starts the client `android` launches.
  if (values.restart && command !== "android") {
    usage("sol android --restart  (--restart is only valid with the android command)")
  }
  // --env sets a variable in the environment of the client `android` launches.
  if (values.env?.length && command !== "android") {
    usage("sol android --env NAME=value  (--env is only valid with the android command)")
  }
  // --server points a standalone client at a dev server; `run` and `server`
  // own their server side, so it is valid nowhere else.
  if (values.server && command !== "client") {
    usage("sol client --server <host:port>  (--server is only valid with the client command)")
  }
  // --json is the dev server's rebuild contract (bundle.ts), the build
  // flows' read of the built assets (assets/main.ts), and the census
  // summary's machine-readable form.
  let census = command === "android" && values.census
  if (values.json && command !== "bundle" && command !== "assets" && !census) {
    usage("sol <bundle|assets|android --census> --json  (--json is only valid with the bundle and assets commands and android --census)")
  }
  // --assets-json hands the dev server's built assets to its rebuild
  // (server/rebuild.ts), for the manifest.
  if (values["assets-json"] !== undefined && !(command === "bundle" && values.json)) {
    usage("sol bundle --json --assets-json <file>  (--assets-json is only valid with bundle --json)")
  }
  // --prepare is the asset stage's own call back into bun (assets/prepare.ts).
  if (values.prepare !== undefined && command !== "assets") {
    usage("sol assets --prepare <dir> <tool>...  (--prepare is only valid with the assets command)")
  }
  // --raw-assets serves assets/ as it is: no tool runs.
  if (values["raw-assets"] && command !== "run" && command !== "server" && command !== "demo") {
    usage("sol <run|server|demo> --raw-assets  (--raw-assets is only valid with the run, server and demo commands)")
  }
  // --census reads the compositor's record of the client's presents; its
  // options mean nothing without it.
  if (values.census && command !== "android") {
    usage("sol android --census  (--census is only valid with the android command)")
  }
  if ((values.clear || values.seconds !== undefined || values.layer !== undefined) && !census) {
    usage("sol android --census [--clear] [--seconds <N>] [--layer <name>]  (only valid with android --census)")
  }
  // --filter picks tests by name.
  if (values.filter !== undefined && command !== "test") {
    usage("sol test --filter <text>  (--filter is only valid with the test command)")
  }
  // --seed picks the sequence Math.random runs on in the tests, or in a render.
  if (values.seed !== undefined && command !== "test" && command !== "render") {
    usage("sol <test|render> --seed <n>  (--seed is only valid with the test and render commands)")
  }
  // --settle and --strict shape a render.
  if ((values.settle || values.strict) && command !== "render") {
    usage("sol render [--settle] [--strict]  (--settle and --strict are only valid with the render command)")
  }
  // --runtime scaffolds the app's own runtime.
  if (values.runtime && command !== "init") {
    usage("sol init [<dir>] --runtime  (--runtime is only valid with the init command)")
  }
  // --with names the extensions of a new project.
  if (values.with !== undefined && command !== "init") {
    usage("sol init <dir> --with <extensions>  (--with is only valid with the init command)")
  }
  // --only runs one layer of the tests.
  if (values.only !== undefined && command !== "test") {
    usage("sol test --only <flux|app>  (--only is only valid with the test command)")
  }
  // --durations lists every test with its time.
  if (values.durations && command !== "test") {
    usage("sol test --durations  (--durations is only valid with the test command)")
  }
  // --port binds the dev server (`run`, `server`) or picks one (`client`,
  // `android`, `mcp`).
  if (port !== undefined && !serves && command !== "client" && command !== "android" && command !== "mcp") {
    usage("sol <run|server|demo|client|android|mcp> --port <N>  (--port is only valid with the run, server, demo, client, android and mcp commands)")
  }
  // --file/--project resolve a file argument in a project directory.
  if ((values.file || values.project) && !onApp) {
    usage("sol <run|server|bundle|pack|render> <file> [--file|--project]  (only valid with the run, server, bundle, pack and render commands)")
  }
  // --lan binds every interface of a server being started.
  if (values.lan && !serves) {
    usage("sol <run|server|demo> --lan  (--lan is only valid with the run, server and demo commands)")
  }
  // --lan-control opens the control API to the network --lan lets in.
  if (values["lan-control"] && !(serves && values.lan)) {
    usage("sol <run|server|demo> --lan --lan-control  (--lan-control needs --lan)")
  }
  // --no-discovery keeps the server --lan opens out of the Player's list.
  if (values["no-discovery"] && !(serves && values.lan)) {
    usage("sol <run|server|demo> --lan --no-discovery  (--no-discovery needs --lan)")
  }
}
