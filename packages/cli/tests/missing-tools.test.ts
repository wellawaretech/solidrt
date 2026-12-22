// The CLI's runs of commands it can do without (src/lib/spawn.ts): with git
// and ps off PATH, the version falls back to the package's, the launcher's
// SIGHUP reading says what it can, and killTree still kills the process
// itself. Each runs in bun (the CLI's runtime), started by its absolute path
// with a PATH that holds nothing.
import { expect, test } from "flux:test"
import { alive, descendants, kill, pid, platform } from "flux:process"
import { command } from "flux:subprocess"
import { dir, realpath } from "flux:fs"
import { join } from "flux:path"
import { sleeper, until } from "./process-tree.ts"

/** The bun running this suite's CLI, by its absolute path. */
async function bunPath(): Promise<string> {
  let found = await command("bun", ["-e", "console.log(process.execPath)"]).output()
  return found.stdout.toString().trim()
}

/** Run `script` in bun with an empty PATH (a folder of its own, removed
 * after); its output. */
async function withoutTools(script: string) {
  let empty = join(await realpath("."), "empty-path")
  await dir(empty).create()
  try {
    let run = command(await bunPath(), ["-e", script], { env: { PATH: empty } })
    return await run.output()
  } finally {
    let remove =
      platform === "win32"
        ? command("cmd", ["/c", "rmdir", "/s", "/q", empty])
        : command("rm", ["-rf", empty])
    await remove.output()
  }
}

/** A module of the CLI's src/lib, by its absolute path. */
async function lib(name: string): Promise<string> {
  return JSON.stringify(join(await realpath("../../.."), "src", "lib", name))
}

test("the version falls back to the package's without git", async () => {
  let run = await withoutTools(
    `import { CLI_VERSION } from ${await lib("project.ts")}; console.log(CLI_VERSION)`,
  )
  expect(run.success).toBe(true)
  expect(run.stdout.toString().trim()).toBe("0.0.0")
})

test("the launcher's SIGHUP reading does not need ps", async () => {
  let run = await withoutTools(
    `import { hangupIgnored } from ${await lib("hangup.ts")}; console.log(hangupIgnored())`,
  )
  expect(run.success).toBe(true)
  // Linux reads its own status file; elsewhere, without ps, it cannot say.
  let expected = platform === "linux" ? "false" : "null"
  expect(run.stdout.toString().trim()).toBe(expected)
})

test("killTree kills the process itself without ps or taskkill", async () => {
  let target = await sleeper(false)
  try {
    let run = await withoutTools(
      `import { killTree } from ${await lib("kill-tree.ts")}; killTree(${target.pid})`,
    )
    expect(run.success).toBe(true)
    expect(await until(() => !alive(target.pid!))).toBe(true)
  } finally {
    for (let d of descendants(pid)) kill(d.pid, { startedAt: d.startedAt })
  }
})
