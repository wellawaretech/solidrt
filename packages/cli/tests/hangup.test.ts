// The launcher's reading of an inherited SIGHUP ignore (src/lib/hangup.ts),
// in bun as the launcher runs it: started through a shell that ignores
// SIGHUP first (as nohup does) it reads true, else false. Linux reads its
// own status file; macOS and the BSDs read `ps -o sigignore=`, so this is
// what proves that column there (the macOS CI job runs it). Windows has no
// SIGHUP to ignore.
import { expect, test } from "flux:test"
import { platform } from "flux:process"
import { command } from "flux:subprocess"
import { join } from "flux:path"
import { realpath } from "flux:fs"

if (platform === "win32") {
  test("hangupIgnored cannot say on Windows", async () => {
    let hangup = JSON.stringify(join(await realpath("../../.."), "src", "lib", "hangup.ts"))
    let script = `import { hangupIgnored } from ${hangup}; console.log(hangupIgnored())`
    let run = await command("bun", ["-e", script]).output()
    expect(run.stdout.toString().trim()).toBe("null")
  })
} else {
  test("hangupIgnored reads what the launcher was started with", async () => {
    let hangup = JSON.stringify(join(await realpath("../../.."), "src", "lib", "hangup.ts"))
    let script = `import { hangupIgnored } from ${hangup}; console.log(hangupIgnored())`
    let reading = async (trap: string) => {
      let run = await command("sh", ["-c", `${trap}exec bun -e "$0"`, script]).output()
      return run.stdout.toString().trim()
    }
    expect(await reading("trap '' HUP; ")).toBe("true")
    expect(await reading("")).toBe("false")
  })
}
