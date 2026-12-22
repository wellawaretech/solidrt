// cli/strip-glsl (tools/strip-glsl.ts), the tool the asset stage runs on
// the shaders under assets/ in production flows: its declaration, its
// converting form on a request file and its hand-run form, both through
// `sol tool` as a user runs them. The stripping itself is
// glsl-comments.test.ts's.
import { expect, test } from "flux:test"
import { dir, file, realpath, rm } from "flux:fs"
import { join } from "flux:path"
import { convertResult, toolDeclaration } from "@solidrt/core/convert"
import { stripGlslComments } from "../src/bundle/glsl-comments.ts"
import { cliDir, sol } from "./assets-harness.ts"

const SHADER = "void main() { // the entry\n  gl_FragColor = vec4(1.0); /* white */\n}\n"

async function withFolder(name: string, body: (folder: string) => Promise<void>) {
  let folder = join(await realpath("."), name)
  await rm(folder, { recursive: true, force: true })
  await dir(join(folder, "assets")).create()
  try {
    await body(folder)
  } finally {
    await rm(folder, { recursive: true, force: true })
  }
}

test("the declaration binds the shader extensions in production flows only", async () => {
  let declaration = toolDeclaration(await file(join(await cliDir(), "tools", "strip-glsl.tool.json")).json())
  expect(declaration.sources).toEqual(["**/*.glsl", "**/*.vert", "**/*.frag"])
  expect(declaration.profile).toBe("production")
})

test("the converting form writes the shader without comments and reads nothing else", async () => {
  await withFolder("strip-convert", async (project) => {
    await file(join(project, "assets", "a.frag")).write(SHADER)
    let request = join(project, "request.json")
    let output = join(project, "out.frag")
    let result = join(project, "result.json")
    let cache = join(project, "cache")
    await dir(cache).create()
    await file(request).write(JSON.stringify({ version: 1, project, source: "assets/a.frag", output, result, options: {}, cache, profile: "production" }))
    let run = await sol(project, ["tool", "cli/strip-glsl", "--convert", request])
    expect(run.code).toBe(0)
    expect(await file(output).text()).toBe(stripGlslComments([SHADER])[0]!)
    expect(convertResult(await file(result).json())).toEqual({ inputs: [], consumed: [], cache: [] })
    // An option it does not take fails the conversion and names the key.
    await file(request).write(JSON.stringify({ version: 1, project, source: "assets/a.frag", output, result, options: { keep: true }, cache, profile: "production" }))
    let wrong = await sol(project, ["tool", "cli/strip-glsl", "--convert", request])
    expect(wrong.code).toBe(1)
    expect(wrong.stderr).toContain('Unknown option "keep"')
  })
})

test("the converting form bounds the source by maxBytes, read as a positive integer only", async () => {
  await withFolder("strip-bound", async (project) => {
    await file(join(project, "assets", "a.frag")).write(SHADER)
    let request = join(project, "request.json")
    let output = join(project, "out.frag")
    let result = join(project, "result.json")
    let cache = join(project, "cache")
    await dir(cache).create()
    let run = async (options: Record<string, unknown>) => {
      await file(request).write(JSON.stringify({ version: 1, project, source: "assets/a.frag", output, result, options, cache, profile: "production" }))
      return sol(project, ["tool", "cli/strip-glsl", "--convert", request])
    }
    let over = await run({ maxBytes: SHADER.length - 1 })
    expect(over.code).toBe(1)
    // One sentence, without the source's path: the stage puts it in front.
    expect(over.stderr).toBe(`The source is ${SHADER.length} bytes, over the limit of ${SHADER.length - 1} (maxBytes)\n`)
    let text = await run({ maxBytes: String(SHADER.length) })
    expect(text.code).toBe(1)
    expect(text.stderr).toBe(`Option "maxBytes" must be a positive integer, not "${SHADER.length}"\n`)
    expect((await run({ maxBytes: SHADER.length })).code).toBe(0)
    // A missing request path is one sentence and the usage, not a stack.
    let bare = await sol(project, ["tool", "cli/strip-glsl", "--convert"])
    expect(bare.code).toBe(1)
    expect(bare.stderr.startsWith("--convert needs the path of a request file after it\nUsage: ")).toBe(true)
    expect(bare.stderr.includes("    at ")).toBe(false)
  })
})

test("the hand-run form writes -o, and refuses to write over its input", async () => {
  await withFolder("strip-hand", async (folder) => {
    await file(join(folder, "a.glsl")).write(SHADER)
    let run = await sol(folder, ["tool", "cli/strip-glsl", "a.glsl", "-o", "b.glsl"])
    expect(run.code).toBe(0)
    expect(await file(join(folder, "b.glsl")).text()).toBe(stripGlslComments([SHADER])[0]!)
    let over = await sol(folder, ["tool", "cli/strip-glsl", "a.glsl", "-o", "a.glsl"])
    expect(over.code).toBe(1)
    expect(await file(join(folder, "a.glsl")).text()).toBe(SHADER)
  })
})

test("a source that is no regular file, a missing source and a request file that is not one fail in one sentence", async () => {
  await withFolder("strip-sources", async (project) => {
    let request = join(project, "request.json")
    let output = join(project, "out.frag")
    let result = join(project, "result.json")
    let cache = join(project, "cache")
    await dir(cache).create()
    let run = async (source: string) => {
      await file(request).write(JSON.stringify({ version: 1, project, source, output, result, options: {}, cache, profile: "production" }))
      return sol(project, ["tool", "cli/strip-glsl", "--convert", request])
    }
    let folder = await run("assets")
    expect(folder.code).toBe(1)
    expect(folder.stderr).toBe("The source is not a regular file\n")
    let gone = await run("assets/gone.frag")
    expect(gone.code).toBe(1)
    expect(gone.stderr).toBe("The source does not exist\n")
    // The request names the other file it is, in front.
    await file(request).write(JSON.stringify({ version: 1 }))
    let wrong = await sol(project, ["tool", "cli/strip-glsl", "--convert", request])
    expect(wrong.code).toBe(1)
    expect(wrong.stderr.startsWith(`${request}: Convert request: `)).toBe(true)
  })
})

test("the hand-run form bounds the shader by --max-bytes, a count in digits", async () => {
  await withFolder("strip-flags", async (folder) => {
    await file(join(folder, "a.glsl")).write(SHADER)
    let over = await sol(folder, ["tool", "cli/strip-glsl", "a.glsl", "-o", "b.glsl", "--max-bytes", String(SHADER.length - 1)])
    expect(over.code).toBe(1)
    expect(over.stderr).toBe(`a.glsl: The source is ${SHADER.length} bytes, over the limit of ${SHADER.length - 1} (--max-bytes)\n`)
    let bad = await sol(folder, ["tool", "cli/strip-glsl", "a.glsl", "-o", "b.glsl", "--max-bytes", "64k"])
    expect(bad.code).toBe(1)
    expect(bad.stderr.startsWith('--max-bytes takes a positive whole number in decimal digits, not "64k"\nUsage: ')).toBe(true)
    let folderRun = await sol(folder, ["tool", "cli/strip-glsl", "assets", "-o", "b.glsl"])
    expect(folderRun.stderr).toBe("assets: The source is not a regular file\n")
    let ok = await sol(folder, ["tool", "cli/strip-glsl", "a.glsl", "-o", "b.glsl", "--max-bytes", String(SHADER.length)])
    expect(ok.code).toBe(0)
  })
})
