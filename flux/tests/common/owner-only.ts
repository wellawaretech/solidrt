// Who can read a file, asked of the system's own tool. Not a test file:
// `sol test` runs only `*.test.ts`.
import { platform } from "flux:process"
import { command } from "flux:subprocess"

/** Whether only this user reads the file: its mode, or on Windows one access
 * entry, full and not inherited. */
export async function ownerOnly(path: string): Promise<boolean> {
  let [tool, ...args] = platform === "win32" ? ["icacls", path] : ["ls", "-l", path]
  let stdout = String((await command(tool, args).output()).stdout)
  if (platform !== "win32") return stdout.startsWith("-rw-------")
  let entries = stdout.split("\n").filter((line) => line.includes(":("))
  let [entry = ""] = entries
  return entries.length === 1 && entry.trimEnd().endsWith(":(F)") && !entry.includes("(I)")
}

/** Let everyone read a file that was just made; on Windows it has the
 * folder's entries already. */
export async function readableByAll(path: string): Promise<void> {
  if (platform !== "win32") await command("chmod", ["644", path]).output()
}
