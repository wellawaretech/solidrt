// The async twins of the compiling calls and of readTexture on a live GPU
// (okf/backlog/gpu-async-compile-readback.md): what the call can check
// throws at the call under the twin's name; the work runs as a job whose
// promise settles at the start of a later frame, with the sync form's
// message on a failure; `settle` waits for a job in flight.
//
// A rejection's handler is attached when the promise is made: the
// promise settles during a frame `settle` runs, and a rejection nobody
// handles by then is reported as uncaught.

import { test, expect } from "@solidrt/test"
import type { TestApp } from "@solidrt/test"
import { createRoot } from "@solidrt/core"
import {
  compileFragmentProgram,
  compileFragmentProgramAsync,
  compileShader,
  compileShaderAsync,
  createPaintShader,
  createPaintShaderAsync,
  createPipelineTextureAsync,
  createRenderPipeline,
  createShaderTarget,
  createShaderTexture,
  createShaderTextureAsync,
  glsl,
  linkProgramAsync,
  readTexture,
  readTextureAsync,
  renderTarget,
} from "../src/gpu.ts"
import type { ProgramId, ShaderStageId, TextureId } from "../src/gpu.ts"

// Target side in pixels: small, a pixel is all a check reads.
const SIDE = 4

// The header rule's mismatch message, after the API name and the stage.
const HAS_VERSION = "this source has its own #version line: pass header: false"

// A covering-triangle vertex stage under the stage header.
const VERTEX = glsl`
  out vec2 vUV;
  void main() {
    vec2 p = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));
    vUV = p;
    gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
  }
`

// A fragment stage under the stage header, one exact color.
const FRAGMENT = glsl`
  in vec2 vUV;
  void main() {
    fragColor = vec4(1.0, 0.0, 1.0, 1.0);
  }
`

// The same color as a fragment body under the fragment contract.
const BODY = glsl`
  void main() {
    fragColor = vec4(1.0, 0.0, 1.0, 1.0);
  }
`

// What both draw, as RGBA8.
const MAGENTA = [255, 0, 255, 255]

// A fragment that does not compile: an undeclared name.
const BAD = glsl`
  void main() {
    fragColor = vec4(missing, 1.0);
  }
`

// A complete source, refused under `header: true`.
const COMPLETE = glsl`#version 300 es
  precision highp float;
  out vec4 fragColor;
  void main() {
    fragColor = vec4(1.0);
  }
`

// A pipeline fragment stage drawing the same color.
const PIPELINE_FRAGMENT = glsl`
  void main() {
    fragColor = vec4(1.0, 0.0, 1.0, 1.0);
  }
`

// The ids of the textures the inventory lists under `label`.
function labelled(app: TestApp, label: string): number[] {
  let textures = app.gpu({ label }).textures as { id: number; label?: string }[]
  return textures.filter(t => t.label === label).map(t => t.id)
}

// The message a sync call throws.
function thrown(call: () => unknown): string {
  try {
    call()
  } catch (error) {
    return (error as Error).message
  }
  throw new Error("expected a throw")
}

// The first pixel a program draws into a fresh target.
function firstPixel(program: ProgramId): number[] {
  let target = createShaderTarget(createRenderPipeline(program), SIDE, SIDE)
  let { data } = readTexture(target)
  return Array.from(data.subarray(0, MAGENTA.length))
}

test("compileShaderAsync and linkProgramAsync feed createRenderPipeline", async app => {
  await app.mount(() => <view />)
  let vertex = compileShaderAsync("vertex", VERTEX, { header: true })
  let fragment = compileShaderAsync("fragment", FRAGMENT, { header: true })
  await app.settle()
  let linked = linkProgramAsync(await vertex, await fragment, { label: "async-linked" })
  await app.settle()
  let program = await linked
  expect(firstPixel(program)).toEqual(MAGENTA)
  let programs = app.gpu({ label: "async-linked" }).programs as { id: number }[]
  expect(programs.map(p => p.id)).toEqual([program])
})

test("compileFragmentProgramAsync resolves an ordinary program", async app => {
  await app.mount(() => <view />)
  let compiled = compileFragmentProgramAsync(BODY, { label: "async-fragment" })
  await app.settle()
  let program = await compiled
  expect(firstPixel(program)).toEqual(MAGENTA)
  expect(firstPixel(compileFragmentProgram(BODY))).toEqual(MAGENTA)
})

test("a rejection carries the sync form's message", async app => {
  await app.mount(() => <view />)
  let stage = compileShaderAsync("fragment", BAD, { header: true }).then(
    () => "resolved",
    (error: Error) => error.message,
  )
  let body = compileFragmentProgramAsync(BAD).then(
    () => "resolved",
    (error: Error) => error.message,
  )
  await app.settle()
  let sync = thrown(() => compileShader("fragment", BAD, { header: true }))
  expect(sync).toContain("compileShader: fragment shader compile failed")
  expect(await stage).toBe(sync.replace(/^compileShader:/, "compileShaderAsync:"))
  let syncBody = thrown(() => compileFragmentProgram(BAD))
  expect(await body).toBe(syncBody.replace(/^compileFragmentProgram:/, "compileFragmentProgramAsync:"))
})

test("what the call can check throws at the call", async app => {
  await app.mount(() => <view />)
  expect(() => compileShaderAsync("geometry" as "vertex", FRAGMENT)).toThrow(
    "compileShaderAsync: unsupported shader stage 'geometry' (expected vertex|fragment)",
  )
  expect(() => compileShaderAsync("fragment", COMPLETE, { header: true })).toThrow(
    "compileShaderAsync: fragment shader: " + HAS_VERSION,
  )
  expect(() => compileFragmentProgramAsync(COMPLETE)).toThrow("compileFragmentProgramAsync: fragment shader: " + HAS_VERSION)
  let missing = 999 as ShaderStageId
  expect(() => linkProgramAsync(missing, missing)).toThrow(`linkProgramAsync: shader ${missing} not found`)
})

test("settle waits for a job in flight", async app => {
  await app.mount(() => <view />)
  let landed = false
  compileShaderAsync("fragment", FRAGMENT, { header: true }).then(() => {
    landed = true
  })
  expect(landed).toBe(false)
  await app.settle()
  expect(landed).toBe(true)
})

test("readTextureAsync after renderTarget equals readTexture", async app => {
  await app.mount(() => <view />)
  let pipeline = createRenderPipeline(compileFragmentProgram(BODY))
  let target = createShaderTarget(pipeline, SIDE, SIDE, null, { render: "manual" })
  let before = readTextureAsync(target)
  renderTarget(target)
  let after = readTextureAsync(target)
  await app.settle()
  let early = await before
  expect(early.width).toBe(SIDE)
  expect(Array.from(early.data).every(b => b === 0)).toBe(true)
  let late = await after
  expect(Array.from(late.data)).toEqual(Array.from(readTexture(target).data))
  expect(Array.from(late.data.subarray(0, MAGENTA.length))).toEqual(MAGENTA)
})

test("readTextureAsync throws at the call for what cannot be read", async app => {
  await app.mount(() => <view />)
  let missing = 999999 as TextureId
  expect(() => readTextureAsync(missing)).toThrow(`readTextureAsync: texture ${missing} not found`)
})

test("the fused twins resolve targets that draw", async app => {
  await app.mount(() => <view />)
  let fragment = createShaderTextureAsync(BODY, SIDE, SIDE, null, { label: "async-fused" })
  let pipeline = createPipelineTextureAsync(VERTEX, PIPELINE_FRAGMENT, SIDE, SIDE, null, { label: "async-pipeline" })
  await app.settle()
  let shaderTexture = await fragment
  let pipelineTexture = await pipeline
  expect(Array.from(readTexture(shaderTexture).data.subarray(0, MAGENTA.length))).toEqual(MAGENTA)
  expect(Array.from(readTexture(pipelineTexture).data.subarray(0, MAGENTA.length))).toEqual(MAGENTA)
  expect(labelled(app, "async-fused")).toEqual([shaderTexture])
})

test("a fused twin with an unknown param rejects with the sync message", async app => {
  await app.mount(() => <view />)
  let rejected = createShaderTextureAsync(BODY, SIDE, SIDE, { uNope: 1 }).then(
    () => "resolved",
    (error: Error) => error.message,
  )
  await app.settle()
  let sync = thrown(() => createShaderTexture(BODY, SIDE, SIDE, { uNope: 1 }))
  expect(await rejected).toBe(sync.replace(/^createShaderTexture:/, "createShaderTextureAsync:"))
  expect(() => createShaderTextureAsync(COMPLETE, SIDE, SIDE)).toThrow(
    "createShaderTextureAsync: fragment shader: " + HAS_VERSION,
  )
})

test("owner disposal destroys a late fused result", async app => {
  await app.mount(() => <view />)
  let made!: Promise<TextureId>
  createRoot(dispose => {
    made = createShaderTextureAsync(BODY, SIDE, SIDE, null, { label: "async-late" })
    dispose()
  })
  let outcome = made.then(
    () => "resolved",
    (error: Error) => error.message,
  )
  await app.settle()
  expect(await outcome).toBe("createShaderTextureAsync: owner disposed before the compile finished")
  await app.settle()
  expect(labelled(app, "async-late")).toEqual([])
})

test("createPaintShaderAsync resolves a paint shader, its failures as the sync form", async app => {
  await app.mount(() => <view />)
  let linked = createPaintShaderAsync(BODY, { label: "async-paint" })
  let failed = createPaintShaderAsync(BAD).then(
    () => "resolved",
    (error: Error) => error.message,
  )
  await app.settle()
  let id = await linked
  let shaders = app.gpu({ label: "async-paint" }).paintShaders as { id: number; label?: string }[]
  expect(shaders.filter(p => p.label === "async-paint").map(p => p.id)).toEqual([id])
  let sync = thrown(() => createPaintShader(BAD))
  expect(await failed).toBe(sync.replace(/^createPaintShader:/, "createPaintShaderAsync:"))
  expect(() => createPaintShaderAsync(COMPLETE)).toThrow("createPaintShaderAsync: A paint shader source is fragment-only")
})

// A cross-check of the reload cleanup: this test ends with a create in
// flight, and its engine's teardown destroys the reserved id; the next test
// runs on the same client and finds nothing left. Whether the teardown
// meets the job still compiling depends on the harness; the GL test
// (alloy/tests/gpu_async_jobs.rs, the Held seam) is the deterministic one.
test("a create in flight at teardown", async app => {
  await app.mount(() => <view />)
  createShaderTextureAsync(BODY, SIDE, SIDE, null, { label: "async-teardown", autoFree: false }).catch(() => {})
})

test("leaves no texture behind", async app => {
  await app.mount(() => <view />)
  await app.settle()
  expect(labelled(app, "async-teardown")).toEqual([])
})
