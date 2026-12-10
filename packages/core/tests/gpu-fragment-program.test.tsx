// The fragment-program shorthand and the one header rule on a live GPU:
// compileFragmentProgram returns an ordinary program (listed in the
// inventory, accepted by an attributeless pipeline whose target draws the
// covering triangle by default); a fused shader texture is the same draw
// with the program owned by the target (no programId); every compile entry
// throws the two header mismatch messages, the call stating the header and
// the source never sniffed; createShaderTextureMemo rebuilds on a header
// change and keeps its id on a size change.

import { test, expect } from "@solidrt/test"
import type { TestApp } from "@solidrt/test"
import { createSignal, flush } from "@solidrt/core"
import {
  compileFragmentProgram,
  compileShader,
  createPipelineTexture,
  createRenderPipeline,
  createShaderTarget,
  createShaderTexture,
  createShaderTextureMemo,
  glsl,
} from "../src/gpu.ts"
import type { ProgramId, ShaderSpec, TextureId } from "../src/gpu.ts"

type Target = { textureId: number; kind: string; label?: string; programId?: number; drawCount?: number }

// Target side in pixels: small, nothing here reads pixels.
const SIDE = 4
// The attributeless default draw: the covering triangle's vertex count.
const COVERING_TRIANGLE = 3

// The two mismatch messages, after the API name and the stage.
const HAS_VERSION = "this source has its own #version line: pass header: false"
const NEEDS_VERSION = "a complete source starts with #version 300 es, or pass header: true"

// A fragment body under the fragment contract header (the default).
const BODY = glsl`
  void main() {
    fragColor = vec4(vUV, 0.0, 1.0);
  }
`

// The same fragment as a complete source (`header: false`).
const COMPLETE = glsl`#version 300 es
  precision highp float;
  in vec2 vUV;
  out vec4 fragColor;
  void main() {
    fragColor = vec4(vUV, 0.0, 1.0);
  }
`

// A pipeline vertex stage under the stage header: a covering triangle.
const VERTEX_BODY = glsl`
  void main() {
    vec2 p = vec2(gl_VertexID == 1 ? 3.0 : -1.0, gl_VertexID == 2 ? 3.0 : -1.0);
    gl_Position = vec4(p, 0.0, 1.0);
  }
`

// The same vertex stage as a complete source.
const VERTEX_COMPLETE = glsl`#version 300 es
  void main() {
    vec2 p = vec2(gl_VertexID == 1 ? 3.0 : -1.0, gl_VertexID == 2 ? 3.0 : -1.0);
    gl_Position = vec4(p, 0.0, 1.0);
  }
`

// A pipeline fragment under the stage header (no vUV there).
const PIPELINE_FRAGMENT_BODY = glsl`
  void main() {
    fragColor = vec4(1.0);
  }
`

// The same pipeline fragment as a complete source.
const PIPELINE_FRAGMENT_COMPLETE = glsl`#version 300 es
  precision highp float;
  out vec4 fragColor;
  void main() {
    fragColor = vec4(1.0);
  }
`

function targets(app: TestApp, label?: string): Target[] {
  return app.gpu(label === undefined ? {} : { label }).pipelines as Target[]
}

function target(app: TestApp, label: string): Target {
  let found = targets(app, label).find(t => t.label === label)
  if (found === undefined) throw new Error("target not in the inventory: " + label)
  return found
}

test("compileFragmentProgram returns an ordinary program an attributeless pipeline draws", async app => {
  let program!: ProgramId
  await app.mount(() => {
    program = compileFragmentProgram(BODY, { label: "fp" })
    let pipeline = createRenderPipeline(program, { label: "fp-pipeline" })
    let id = createShaderTarget(pipeline, SIDE, SIDE, null, { label: "fp-target" })
    return <texture src={id} width={SIDE} height={SIDE} />
  })
  let programs = app.gpu({ label: "fp" }).programs as { id: number; label?: string }[]
  expect(programs.map(p => p.id)).toEqual([program])
  let t = target(app, "fp-target")
  expect(t.kind).toBe("pipeline")
  expect(t.programId).toBe(program)
  expect(t.drawCount).toBe(COVERING_TRIANGLE)
})

test("a fused shader texture owns its program alone", async app => {
  await app.mount(() => {
    let fused = createShaderTexture(BODY, SIDE, SIDE, null, { label: "fused" })
    let complete = createShaderTexture(COMPLETE, SIDE, SIDE, null, { label: "fused-complete", header: false })
    return (
      <view>
        <texture src={fused} width={SIDE} height={SIDE} />
        <texture src={complete} width={SIDE} height={SIDE} />
      </view>
    )
  })
  for (let label of ["fused", "fused-complete"]) {
    let t = target(app, label)
    expect(t.kind).toBe("pipeline")
    expect(t.programId).toBeUndefined()
    expect(t.drawCount).toBe(COVERING_TRIANGLE)
    expect(app.gpu({ label }).programs).toEqual([])
  }
})

test("every compile entry throws the header mismatch both ways", async app => {
  await app.mount(() => <view />)
  // The fragment contract entries: header defaults to true.
  expect(() => createShaderTexture(COMPLETE, SIDE, SIDE)).toThrow("createShaderTexture: fragment shader: " + HAS_VERSION)
  expect(() => createShaderTexture(BODY, SIDE, SIDE, null, { header: false })).toThrow("createShaderTexture: fragment shader: " + NEEDS_VERSION)
  expect(() => compileFragmentProgram(COMPLETE)).toThrow("compileFragmentProgram: fragment shader: " + HAS_VERSION)
  expect(() => compileFragmentProgram(BODY, { header: false })).toThrow("compileFragmentProgram: fragment shader: " + NEEDS_VERSION)
  // compileShader: header defaults to false.
  expect(() => compileShader("fragment", BODY)).toThrow("compileShader: fragment shader: " + NEEDS_VERSION)
  expect(() => compileShader("fragment", COMPLETE, { header: true })).toThrow("compileShader: fragment shader: " + HAS_VERSION)
  // createPipelineTexture: one flag for both stages, default true.
  expect(() => createPipelineTexture(VERTEX_COMPLETE, PIPELINE_FRAGMENT_BODY, SIDE, SIDE)).toThrow("createPipelineTexture: vertex shader: " + HAS_VERSION)
  expect(() => createPipelineTexture(VERTEX_BODY, PIPELINE_FRAGMENT_COMPLETE, SIDE, SIDE)).toThrow("createPipelineTexture: fragment shader: " + HAS_VERSION)
  expect(() => createPipelineTexture(VERTEX_BODY, PIPELINE_FRAGMENT_COMPLETE, SIDE, SIDE, null, { header: false })).toThrow(
    "createPipelineTexture: vertex shader: " + NEEDS_VERSION,
  )
  expect(() => createPipelineTexture(VERTEX_COMPLETE, PIPELINE_FRAGMENT_BODY, SIDE, SIDE, null, { header: false })).toThrow(
    "createPipelineTexture: fragment shader: " + NEEDS_VERSION,
  )
})

test("createShaderTextureMemo keeps its id on a size change and rebuilds on a header change", async app => {
  let [spec, setSpec] = createSignal<ShaderSpec>({ fragmentSrc: BODY, width: SIDE, height: SIDE })
  let id!: () => TextureId
  await app.mount(() => {
    id = createShaderTextureMemo(spec)
    return <texture src={id()} width={SIDE} height={SIDE} />
  })
  let first = id()
  setSpec({ fragmentSrc: BODY, width: 2 * SIDE, height: 2 * SIDE })
  flush()
  await app.settle()
  expect(id()).toBe(first)
  setSpec({ fragmentSrc: COMPLETE, header: false, width: 2 * SIDE, height: 2 * SIDE })
  flush()
  await app.settle()
  let second = id()
  expect(second).not.toBe(first)
  let ids = targets(app).map(t => t.textureId)
  expect(ids).toContain(second)
  expect(ids).not.toContain(first)
})
