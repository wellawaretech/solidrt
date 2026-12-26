// createShaderTextureMemo's rebuilds (okf/done/gpu-async-compile-readback.md):
// by default a rebuild compiles as a job and the accessor swaps when it
// lands, keeping the last good id until then; a newer rebuild supersedes
// one still compiling; size and params changes during a rebuild apply to
// the current id and are replayed onto the new one; a failure reaches
// onError and keeps the last good id; an unmount during a rebuild destroys
// the late result and reports nothing; `compile: "sync"` swaps in the same
// effect run.

import { test, expect } from "@solidrt/test"
import type { TestApp } from "@solidrt/test"
import { createRoot, createSignal, flush } from "@solidrt/core"
import { createShaderTexture, createShaderTextureMemo, createTexture, glsl, limits, readTexture } from "../src/gpu.ts"
import { carryTargetParams } from "flux:gpu"
import type { ShaderSpec, TextureId } from "../src/gpu.ts"

// Target side in pixels: small, a pixel is all a check reads.
const SIDE = 4

const RED = glsl`
  void main() {
    fragColor = vec4(1.0, 0.0, 0.0, 1.0);
  }
`

const GREEN = glsl`
  void main() {
    fragColor = vec4(0.0, 1.0, 0.0, 1.0);
  }
`

const BLUE = glsl`
  void main() {
    fragColor = vec4(0.0, 0.0, 1.0, 1.0);
  }
`

// Red by a uniform only this source declares.
const RED_BY_PARAM = glsl`
  uniform float uRed;
  void main() {
    fragColor = vec4(uRed, 0.0, 0.0, 1.0);
  }
`

// A fragment that does not compile: an undeclared name.
const BAD = glsl`
  void main() {
    fragColor = vec4(missing, 1.0);
  }
`

const RED_PX = [255, 0, 0, 255]
const GREEN_PX = [0, 255, 0, 255]
const BLUE_PX = [0, 0, 255, 255]

function spec(fragmentSrc: string, more: Partial<ShaderSpec> = {}): ShaderSpec {
  return { fragmentSrc, width: SIDE, height: SIDE, ...more }
}

// The first pixel of texture `id`.
function firstPixel(id: TextureId): number[] {
  return Array.from(readTexture(id).data.subarray(0, RED_PX.length))
}

// Every texture id in the inventory.
function textureIds(app: TestApp): number[] {
  return (app.gpu().textures as { id: number }[]).map(t => t.id)
}

test("a source change keeps the old id until the rebuild lands", async app => {
  let [current, setCurrent] = createSignal(spec(RED))
  let id!: () => TextureId
  await app.mount(() => {
    id = createShaderTextureMemo(current)
    return <texture src={id()} width={SIDE} height={SIDE} />
  })
  let first = id()
  setCurrent(spec(GREEN))
  flush()
  expect(id()).toBe(first)
  expect(firstPixel(id())).toEqual(RED_PX)
  await app.settle()
  expect(id()).not.toBe(first)
  expect(firstPixel(id())).toEqual(GREEN_PX)
  expect(textureIds(app)).not.toContain(first)
})

test("two quick changes end on the latest source and destroy the superseded result", async app => {
  let [current, setCurrent] = createSignal(spec(RED))
  let id!: () => TextureId
  await app.mount(() => {
    id = createShaderTextureMemo(current)
    return <texture src={id()} width={SIDE} height={SIDE} />
  })
  let first = id()
  let before = textureIds(app)
  setCurrent(spec(GREEN))
  flush()
  setCurrent(spec(BLUE))
  flush()
  await app.settle()
  expect(firstPixel(id())).toEqual(BLUE_PX)
  let after = textureIds(app)
  expect(after.filter(t => !before.includes(t))).toEqual([id()])
  expect(after).not.toContain(first)
})

test("a bad source calls onError and keeps the last good id", async app => {
  let [current, setCurrent] = createSignal(spec(RED))
  let errors: unknown[] = []
  let id!: () => TextureId
  await app.mount(() => {
    id = createShaderTextureMemo(current, { onError: error => errors.push(error) })
    return <texture src={id()} width={SIDE} height={SIDE} />
  })
  let first = id()
  setCurrent(spec(BAD))
  flush()
  await app.settle()
  expect(errors.length).toBe(1)
  expect((errors[0] as Error).message).toContain("createShaderTextureAsync: fragment shader compile failed")
  expect(id()).toBe(first)
  expect(firstPixel(id())).toEqual(RED_PX)
})

test("owner disposal during a rebuild destroys the late result without calling onError", async app => {
  await app.mount(() => <view />)
  let [current, setCurrent] = createSignal(spec(RED))
  let errors: unknown[] = []
  let before = textureIds(app)
  let dispose!: () => void
  createRoot(d => {
    dispose = d
    createShaderTextureMemo(current, { onError: error => errors.push(error) })
  })
  flush()
  setCurrent(spec(GREEN))
  flush()
  dispose()
  await app.settle()
  expect(errors).toEqual([])
  expect(textureIds(app).filter(t => !before.includes(t))).toEqual([])
})

test("a filter change rebuilds through the async path like a source change", async app => {
  let [current, setCurrent] = createSignal(spec(RED))
  let id!: () => TextureId
  await app.mount(() => {
    id = createShaderTextureMemo(current)
    return <texture src={id()} width={SIDE} height={SIDE} />
  })
  let first = id()
  setCurrent(spec(RED, { filter: "nearest" }))
  flush()
  expect(id()).toBe(first)
  await app.settle()
  expect(id()).not.toBe(first)
  let sampling = (app.gpu().textures as { id: number; sampler: { filter: string } }[]).find(t => t.id === id())
  expect(sampling?.sampler.filter).toBe("nearest")
})

test("a param only the new source declares is applied at the swap", async app => {
  let [current, setCurrent] = createSignal(spec(GREEN))
  let errors: unknown[] = []
  let id!: () => TextureId
  await app.mount(() => {
    id = createShaderTextureMemo(current, { onError: error => errors.push(error) })
    return <texture src={id()} width={SIDE} height={SIDE} />
  })
  setCurrent(spec(RED_BY_PARAM))
  flush()
  // The old program has no uRed: skipped on the current id, without a
  // report.
  setCurrent(spec(RED_BY_PARAM, { params: { uRed: 1 } }))
  flush()
  expect(errors).toEqual([])
  await app.settle()
  expect(errors).toEqual([])
  expect(firstPixel(id())).toEqual(RED_PX)
})

test("a params value of no valid shape during a rebuild is reported once, and the rebuild lands without it", async app => {
  let [current, setCurrent] = createSignal(spec(GREEN))
  let errors: unknown[] = []
  let id!: () => TextureId
  await app.mount(() => {
    id = createShaderTextureMemo(current, { onError: error => errors.push(error) })
    return <texture src={id()} width={SIDE} height={SIDE} />
  })
  setCurrent(spec(RED_BY_PARAM, { params: { uRed: 1 } }))
  flush()
  setCurrent(spec(RED_BY_PARAM, { params: { uRed: "high" as unknown as number } }))
  flush()
  expect(errors.length).toBe(1)
  expect((errors[0] as Error).message).toContain("uRed")
  await app.settle()
  expect(errors.length).toBe(1)
  expect(firstPixel(id())).toEqual(RED_PX)
})

test("a spec with a new size and a param the shader refuses changes neither", async app => {
  let [current, setCurrent] = createSignal(spec(RED_BY_PARAM, { params: { uRed: 1 } }))
  let errors: unknown[] = []
  let id!: () => TextureId
  await app.mount(() => {
    id = createShaderTextureMemo(current, { onError: error => errors.push(error) })
    return <texture src={id()} width={SIDE} height={SIDE} />
  })
  let bigger = { width: SIDE * 2, height: SIDE * 2 }
  setCurrent(spec(RED_BY_PARAM, { ...bigger, params: { uTypo: 1 } }))
  flush()
  await app.settle()
  expect(errors.length).toBe(1)
  expect(readTexture(id()).width).toBe(SIDE)
  // The same during a rebuild, where the value has no valid shape.
  setCurrent(spec(GREEN))
  flush()
  setCurrent(spec(GREEN, { ...bigger, params: { uRed: "high" as unknown as number } }))
  flush()
  expect(errors.length).toBe(2)
  expect(readTexture(id()).width).toBe(SIDE)
  await app.settle()
  expect(errors.length).toBe(2)
  expect(readTexture(id()).width).toBe(SIDE)
  expect(firstPixel(id())).toEqual(GREEN_PX)
})

test("a size the device refuses leaves the params it came with, and the next spec sets them back", async app => {
  let [current, setCurrent] = createSignal(spec(RED_BY_PARAM, { params: { uRed: 1 } }))
  let errors: unknown[] = []
  let id!: () => TextureId
  await app.mount(() => {
    id = createShaderTextureMemo(current, { onError: error => errors.push(error) })
    return <texture src={id()} width={SIDE} height={SIDE} />
  })
  setCurrent(spec(RED_BY_PARAM, { width: limits.maxTextureSize + 1, params: { uRed: 0 } }))
  flush()
  expect(errors.length).toBe(1)
  setCurrent(spec(RED_BY_PARAM, { params: { uRed: 1 } }))
  flush()
  await app.settle()
  expect(errors.length).toBe(1)
  expect(readTexture(id()).width).toBe(SIDE)
  expect(firstPixel(id())).toEqual(RED_PX)
})

test("carryTargetParams writes what the target takes and skips the rest", async app => {
  let id!: TextureId
  let plain!: TextureId
  await app.mount(() => {
    id = createShaderTexture(RED_BY_PARAM, SIDE, SIDE)
    plain = createTexture(new Uint8Array(SIDE * SIDE * RED_PX.length), SIDE, SIDE)
    return <texture src={id} width={SIDE} height={SIDE} />
  })
  carryTargetParams(id, { uOther: 1, uRed: 1 })
  await app.settle()
  expect(firstPixel(id)).toEqual(RED_PX)
  // A value of another size leaves the last one; no render target takes any.
  carryTargetParams(id, { uRed: [0, 0] })
  carryTargetParams(plain, { uRed: 1 })
  await app.settle()
  expect(firstPixel(id)).toEqual(RED_PX)
  expect(() => carryTargetParams(id, { uRed: "high" as unknown as number })).toThrow("carryTargetParams")
})

test('compile: "sync" swaps in the same effect', async app => {
  let [current, setCurrent] = createSignal(spec(RED))
  let id!: () => TextureId
  await app.mount(() => {
    id = createShaderTextureMemo(current, { compile: "sync" })
    return <texture src={id()} width={SIDE} height={SIDE} />
  })
  let first = id()
  setCurrent(spec(GREEN))
  flush()
  expect(id()).not.toBe(first)
  expect(firstPixel(id())).toEqual(GREEN_PX)
})

test("compile takes only the two words", async app => {
  await app.mount(() => <view />)
  expect(() => createShaderTextureMemo(() => spec(RED), { compile: "later" as "sync" })).toThrow(
    'createShaderTextureMemo: compile must be "async" or "sync", got later',
  )
})
