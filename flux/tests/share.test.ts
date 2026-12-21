// navigator.share. The test host records shares instead of showing a
// sheet, so a call resolves at once, and it reports share available
// whatever the machine has. navigator.share is defined on every build.
import { expect, test } from "flux:test"
import { file } from "flux:fs"

test("the test host reports share available and defines navigator.share", () => {
  expect(Flux.availability("share")).toBe("available")
  expect(typeof navigator.share).toBe("function")
})

test("a share of text, a url and a file from disk resolves", async () => {
  expect(
    await navigator.share!({ title: "Board", text: "My board", url: "https://example.com/board" }),
  ).toBeUndefined()
  let board = file("share-board.txt")
  await board.write("board")
  try {
    expect(await navigator.share!({ files: [await board.blob()] })).toBeUndefined()
  } finally {
    await board.remove()
  }
})

test("a File to write rejects where the engine has no cache folder", async () => {
  // A bare flux engine (this test host) has no cache folder to write to.
  let error = await navigator.share!({ files: [new File(["x"], "x.txt")] }).catch((e: Error) => e)
  expect(error).toBeInstanceOf(Error)
  expect((error as Error).message).toContain("no cache folder")
})

test("a share with nothing to share throws a TypeError", () => {
  expect(() => navigator.share!({})).toThrow(TypeError)
  expect(() => navigator.share!({ files: [] })).toThrow(
    "navigator.share: nothing to share: set title, text, url or files",
  )
  expect(() => navigator.share!(undefined as unknown as ShareData)).toThrow(TypeError)
})

test("files must be Files: a flux:fs handle and a plain Blob are not", () => {
  let message =
    "navigator.share: files must be File objects; share a flux:fs file as `await f.blob()`"
  for (let value of [file("share/board.png"), new Blob(["x"]), "board.png"]) {
    expect(() => navigator.share!({ files: [value as unknown as File] })).toThrow(TypeError)
    expect(() => navigator.share!({ files: [value as unknown as File] })).toThrow(message)
  }
})

test("a field of the wrong type throws", () => {
  expect(() => navigator.share!({ text: 42 as unknown as string })).toThrow(
    "navigator.share: text must be a string",
  )
})
