// file(path).write(data) where data is a string or Uint8Array, read back as
// bytes to keep the focus on write itself.
import { expect, test } from "flux:test"
import { dir, file } from "flux:fs"
import { platform } from "flux:process"
import { command } from "flux:subprocess"

test("writes a string", async () => {
  await file("s.txt").write("content here")
  expect(await file("s.txt").bytes()).toEqual(new TextEncoder().encode("content here"))
})

test("writes a Uint8Array", async () => {
  await file("bytes.bin").write(new Uint8Array([1, 2, 3, 4]))
  expect(await file("bytes.bin").bytes()).toEqual(new Uint8Array([1, 2, 3, 4]))
})

test("overwrites an existing file", async () => {
  await file("over.txt").write("old contents")
  await file("over.txt").write("new")
  expect(await file("over.txt").bytes()).toEqual(new TextEncoder().encode("new"))
})

test("an atomic write replaces the file whole and leaves no temporary behind", async () => {
  await file("doc.txt").write("old contents")
  await file("doc.txt").write("new", { atomic: true })
  expect(await file("doc.txt").text()).toBe("new")
  await file("fresh.txt").write(new Uint8Array([7, 8]), { atomic: true })
  expect(await file("fresh.txt").bytes()).toEqual(new Uint8Array([7, 8]))
  let names = (await dir(".").entries()).map((e) => e.name)
  expect(names.filter((n) => n.endsWith(".tmp"))).toEqual([])
})

test("an atomic write into a missing directory rejects and leaves nothing", async () => {
  await expect(file("no-such-dir/doc.txt").write("x", { atomic: true })).rejects.toThrow()
  expect(await file("no-such-dir/doc.txt").exists()).toBe(false)
})

test("rejects an invalid data type", async () => {
  // @ts-expect-error a number is no data; write has to say so at runtime too
  expect(() => file("never.txt").write(123)).toThrow(
    "data must be a string, a Uint8Array or a Blob",
  )
  expect(await file("never.txt").exists()).toBe(false)
})

// Whether only this user reads the file, as the system's own tool reports
// it: the mode, or on Windows one access entry, full and not inherited.
async function ownerOnly(name: string): Promise<boolean> {
  let [tool, ...args] = platform === "win32" ? ["icacls", name] : ["ls", "-l", name]
  let stdout = String((await command(tool, args).output()).stdout)
  if (platform !== "win32") return stdout.startsWith("-rw-------")
  let entries = stdout.split("\n").filter((line) => line.includes(":("))
  let [entry = ""] = entries
  return entries.length === 1 && entry.trimEnd().endsWith(":(F)") && !entry.includes("(I)")
}

for (let atomic of [false, true]) {
  test(`a private write is for the owner only${atomic ? ", with atomic" : ""}`, async () => {
    let fresh = `fresh-${atomic}.key`
    await file(fresh).write("secret", { atomic, private: true })
    expect(await file(fresh).text()).toBe("secret")
    expect(await ownerOnly(fresh)).toBe(true)

    // A file made without it is narrowed; a Blob takes the same path.
    let old = `old-${atomic}.key`
    await file(old).write("a longer old content", { private: false })
    if (platform !== "win32") await command("chmod", ["644", old]).output()
    expect(await ownerOnly(old)).toBe(false)
    await file(old).write(new Blob(["sec", "ret"]), { atomic, private: true })
    expect(await file(old).text()).toBe("secret")
    expect(await ownerOnly(old)).toBe(true)
  })
}

test("a content document cannot be private", async () => {
  let document = file("content://provider/document/1")
  await expect(document.write("secret", { private: true })).rejects.toThrow("cannot be private")
})

test("rejects an option that is no boolean", async () => {
  // @ts-expect-error private is a boolean; write has to say so at runtime too
  expect(() => file("never.txt").write("x", { private: 0o600 })).toThrow(
    "write: private must be a boolean",
  )
  expect(await file("never.txt").exists()).toBe(false)
})
