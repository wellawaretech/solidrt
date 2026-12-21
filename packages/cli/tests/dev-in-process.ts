// The in-process harness of the reload-plan tests (dev-reload-plan.test.ts):
// the dev server's rebuild path (server/rebuild.ts, watcher.ts) run in the
// test's own process on a copy of fixtures/assets-app (assets-harness.ts,
// withProject), so a test sees what no line of a `sol server` marks: how
// often the stage's loops plan, and the end of a loop it names (a reload's
// loop with nothing to convert prints nothing). The bundle runs as a
// server's does (`sol bundle --json`), each rebuild arms the watch from its
// inputs, a stand-in client records each push, and the lines the server
// would print (its console, the stage's log) are kept, for the waits and
// line counts of dev-harness.ts. Not a test file itself: `sol test` runs
// only `*.test.ts`. Every test runs in an engine of its own, so the server
// modules' state is fresh in each.

import { file } from "flux:fs"
import { join } from "flux:path"
import { env } from "flux:process"
import type { ServerWebSocket } from "flux:http"
import { createStage, type Stage } from "../src/stage/stage.ts"
import { state } from "../src/server/state.ts"
import { stopRebuilds } from "../src/server/rebuild.ts"
import { stopWatcher } from "../src/server/watcher.ts"
import type { ServerConfig } from "../src/server/config.ts"
import type { ClientEntry } from "../src/types/control"
import { cliDir, DATA_DIR, editConfig, withProject } from "./assets-harness.ts"
import { until, type ServerOutput } from "./dev-harness.ts"

export type InProcessServer = ServerOutput & {
  /** How often the stage's loops planned: a loop plans first and again
   * after each batch (Stage.settle). The test resets it. */
  plans: number
  /** The sha256 `path` has in each push's manifest, in order; null for a
   * push that lists no such path. */
  pushes(path: string): (string | null)[]
  /** Run `then` once the next loop the stage starts has ended, before that
   * loop's caller sees its end; resolves once `then` did, and rejects with
   * its error. */
  afterNextLoop(then?: () => Promise<void>): Promise<void>
  /** The text the /assets/ route serves for `path` (the file the last push
   * lists it with), null where it serves none. */
  served(path: string): Promise<string | null>
  /** The state the stage plans for `path` now (what /__control__/assets
   * reports). */
  stateOf(path: string): Promise<string | undefined>
}

// A push's manifest, as a client receives it.
type Manifest = { assets?: { path: string; sha256: string }[] }

/** `promise`'s value; throws its error, or the server's output when it has
 * not settled before the test's time is up (msLeft). */
export async function within<T>(server: ServerOutput, what: string, promise: Promise<T>): Promise<T> {
  let done = false
  let failed = false
  let value: T | undefined
  let error: unknown
  promise.then(
    (result) => {
      value = result
      done = true
    },
    (e) => {
      error = e
      failed = true
    },
  )
  await until(server, what, () => done || failed)
  if (failed) throw error
  return value as T
}

/** A fixture copy with `files` (text by path from the project root)
 * written into it and its rules edited by `edit` (none when null), and
 * `body` given the rebuild path on it in this process; the rebuilds, the
 * watch and the stage stopped, and the copy removed, on every outcome. The
 * caller makes the first push (rebuildAndBroadcast). */
export async function withInProcess(
  name: string,
  edit: ((solidrt: Record<string, any>) => void) | null,
  body: (server: InProcessServer, project: string, stage: Stage) => Promise<void>,
  files: Record<string, string> = {},
) {
  await withProject(name, async (project) => {
    if (edit !== null) await editConfig(project, edit)
    for (let [path, text] of Object.entries(files)) await file(join(project, path)).write(text)
    // What sol sets for the server it starts: the stage prepares the
    // project's tools through it.
    env.SOLIDRT_CLI = await cliDir()
    let output: string[] = []
    let keep = (...parts: unknown[]) => output.push(...parts.map(String).join(" ").split("\n"))
    let consoleWas = { log: console.log, warn: console.warn, error: console.error }
    console.log = keep
    console.warn = keep
    console.error = keep
    let stage = createStage({ project, profile: "dev", log: (line) => keep(`[cli] ${line}`) })
    let messages: string[] = []
    let next: (() => Promise<void>) | null = null
    let server: InProcessServer = {
      output,
      ended: false,
      plans: 0,
      pushes(path) {
        return messages.map((text) => {
          let message = JSON.parse(text)
          let manifest: Manifest | null = typeof message.manifest === "string" ? JSON.parse(message.manifest) : null
          return manifest?.assets?.find((asset) => asset.path === path)?.sha256 ?? null
        })
      },
      afterNextLoop(then = async () => {}) {
        return new Promise<void>((resolve, reject) => {
          next = () => then().then(resolve, reject)
        })
      },
      async served(path) {
        let served = state.assetFiles.get(path)
        return served === undefined ? null : file(served).text()
      },
      async stateOf(path) {
        return (await stage.plan()).find((asset) => asset.path === path)?.state
      },
    }
    state.stage = {
      ...stage,
      async settle(take, hooks = {}) {
        server.plans++
        let then = next
        next = null
        try {
          return await stage.settle(take, {
            ...hooks,
            before(taken, batch) {
              server.plans++
              hooks.before?.(taken, batch)
            },
          })
        } finally {
          await then?.()
        }
      },
    }
    // A client that records each push (rebuild.ts latchAndSend), from the
    // first one on; a `loading` of null is a runtime that sends no `ready`.
    let client = { send: (text: string) => messages.push(text) } as unknown as ServerWebSocket
    state.clients.set(client, { loading: null } as unknown as ClientEntry)
    let entry = join(project, "src", "index.tsx")
    // What the rebuild path reads of a project-mode server's config
    // (main.ts).
    let config: Partial<ServerConfig> = {
      entry,
      sourceDir: join(project, "src"),
      projectDir: project,
      cwd: project,
      entryArgs: [entry, "--project"],
      sol: ["bun", join(await cliDir(), "bin", "sol")],
      proxyHttp: false,
      args: [],
      minify: false,
      cacheDir: join(project, DATA_DIR),
    }
    state.config = config as ServerConfig
    try {
      await body(server, project, stage)
    } finally {
      stopRebuilds()
      stopWatcher()
      await stage.stop()
      state.stage = null
      state.clients.delete(client)
      Object.assign(console, consoleWas)
    }
  })
}
