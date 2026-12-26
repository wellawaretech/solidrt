// `params` and `textures` beside `src` in every order JSX writes them: a
// constant prop is set before a reactive one whatever the order in the
// source, so the element holds what comes before its first `src` and checks
// it there. What a target took once goes along to the next `src`.

import { test, expect } from "@solidrt/test"
import type { TestApp } from "@solidrt/test"
import { createSignal, Errored, flush } from "@solidrt/core"
import { createPaintShader, createShaderTexture, createTexture, glsl, readTexture } from "../src/gpu.ts"
import type { TextureId } from "../src/gpu.ts"

// Target and box side in pixels: small, a pixel is all a check reads.
const SIDE = 4

const RED = glsl`
  uniform float uRed;
  void main() {
    fragColor = vec4(uRed, 0.0, 0.0, 1.0);
  }
`

// The same name beside one that only this program has.
const RED_AND_BLUE = glsl`
  uniform float uRed;
  uniform float uBlue;
  void main() {
    fragColor = vec4(uRed, 0.0, uBlue, 1.0);
  }
`

const GREEN = glsl`
  uniform float uGreen;
  void main() {
    fragColor = vec4(0.0, uGreen, 0.0, 1.0);
  }
`

const SAMPLED = glsl`
  uniform sampler2D uImage;
  void main() {
    fragColor = texture(uImage, vUV);
  }
`

const BLACK_PX = [0, 0, 0, 255]
const RED_PX = [255, 0, 0, 255]
const GREEN_PX = [0, 255, 0, 255]
const MAGENTA_PX = [255, 0, 255, 255]

function target(source: string): TextureId {
  return createShaderTexture(source, SIDE, SIDE)
}

// The first pixel of texture `id`.
function firstPixel(id: TextureId): number[] {
  return Array.from(readTexture(id).data.subarray(0, RED_PX.length))
}

// The first pixel of what the element labelled `label` draws.
async function drawn(app: TestApp, label: string): Promise<number[]> {
  await app.settle()
  return Array.from(app.find({ label }).pixels().data.subarray(0, RED_PX.length))
}

// Mounts every form behind its own error boundary; the message each one
// ended in, "none" for one that mounted.
async function mountErrors(app: TestApp, forms: (() => any)[]): Promise<string[]> {
  let messages = forms.map(() => "none")
  let caught = (index: number, error: any) => {
    messages[index] = String(error()?.message ?? error())
    return <view />
  }
  await app.mount(() => (
    <view>
      {forms.map((form, index) => (
        <Errored fallback={(error: any) => caught(index, error)}>{form()}</Errored>
      ))}
    </view>
  ))
  await app.settle()
  return messages
}

test("texture: constant params beside a reactive src reach the target", async app => {
  let id!: TextureId
  await app.mount(() => {
    id = target(RED)
    let [src] = createSignal(id)
    return <texture src={src()} params={{ uRed: 1 }} />
  })
  await app.settle()
  expect(firstPixel(id)).toEqual(RED_PX)
})

test("texture: reactive params written before a reactive src reach the target", async app => {
  let id!: TextureId
  let [red, setRed] = createSignal(1)
  await app.mount(() => {
    id = target(RED)
    let [src] = createSignal(id)
    return <texture params={{ uRed: red() }} src={src()} />
  })
  await app.settle()
  expect(firstPixel(id)).toEqual(RED_PX)
  setRed(0)
  flush()
  await app.settle()
  expect(firstPixel(id)).toEqual(BLACK_PX)
})

test("texture: params wait for a src that comes later", async app => {
  let id!: TextureId
  let [src, setSrc] = createSignal<TextureId | undefined>(undefined)
  await app.mount(() => {
    id = target(RED)
    return <texture src={src()} params={{ uRed: 1 }} width={SIDE} height={SIDE} />
  })
  await app.settle()
  expect(firstPixel(id)).toEqual(BLACK_PX)
  setSrc(id)
  flush()
  await app.settle()
  expect(firstPixel(id)).toEqual(RED_PX)
})

test("texture: undefined params beside a reactive src are no write", async app => {
  let form = () => {
    let plain = createTexture(new Uint8Array(SIDE * SIDE * RED_PX.length), SIDE, SIDE)
    let [src] = createSignal(plain)
    return <texture src={src()} params={undefined} />
  }
  expect(await mountErrors(app, [form])).toEqual(["none"])
})

test("texture: constant params go along to the next target", async app => {
  let first!: TextureId
  let second!: TextureId
  let third!: TextureId
  let setSrc!: (id: TextureId) => void
  await app.mount(() => {
    first = target(RED)
    second = target(GREEN)
    third = target(RED_AND_BLUE)
    let [src, set] = createSignal(first)
    setSrc = set
    return <texture src={src()} params={{ uRed: 1 }} />
  })
  // A target that lacks the name skips it; one that has it takes it.
  for (let id of [second, third]) {
    setSrc(id)
    flush()
    await app.settle()
  }
  expect(firstPixel(second)).toEqual(BLACK_PX)
  expect(firstPixel(third)).toEqual(RED_PX)
})

test("texture: a change of src takes the names it has of the params", async app => {
  let second!: TextureId
  let setSrc!: (id: TextureId) => void
  await app.mount(() => {
    let first = target(RED_AND_BLUE)
    second = target(RED)
    let [src, set] = createSignal(first)
    setSrc = set
    return <texture src={src()} params={{ uRed: 1, uBlue: 1 }} />
  })
  setSrc(second)
  flush()
  await app.settle()
  expect(firstPixel(second)).toEqual(RED_PX)
})

test("texture: an unknown name throws and names the uniform, in every form", async app => {
  let [value] = createSignal(1)
  let forms = [
    () => <texture src={target(RED)} params={{ uTypo: 1 }} />,
    () => {
      let [src] = createSignal(target(RED))
      return <texture src={src()} params={{ uTypo: 1 }} />
    },
    () => {
      let [src] = createSignal(target(RED))
      return <texture params={{ uTypo: value() }} src={src()} />
    },
  ]
  let messages = await mountErrors(app, forms)
  expect(messages.length).toBe(forms.length)
  for (let message of messages) expect(message).toContain("uTypo")
})

test("shader: constant params and textures beside a reactive src draw", async app => {
  await app.mount(() => {
    let image = createShaderTexture(GREEN, SIDE, SIDE, { uGreen: 1 })
    let [colored] = createSignal(createPaintShader(RED_AND_BLUE))
    let [sampled] = createSignal(createPaintShader(SAMPLED))
    return (
      <view>
        <shader label="colored" src={colored()} params={{ uRed: 1, uBlue: 1 }} width={SIDE} height={SIDE} />
        <shader label="sampled" src={sampled()} textures={{ uImage: image }} width={SIDE} height={SIDE} />
      </view>
    )
  })
  expect(await drawn(app, "colored")).toEqual(MAGENTA_PX)
  expect(await drawn(app, "sampled")).toEqual(GREEN_PX)
})

test("shader: reactive params written before a reactive src draw", async app => {
  let [red, setRed] = createSignal(1)
  await app.mount(() => {
    let [src] = createSignal(createPaintShader(RED))
    return <shader label="box" params={{ uRed: red() }} src={src()} width={SIDE} height={SIDE} />
  })
  expect(await drawn(app, "box")).toEqual(RED_PX)
  setRed(0)
  flush()
  expect(await drawn(app, "box")).toEqual(BLACK_PX)
})

test("shader: an unknown name throws and names the uniform, in every form", async app => {
  let [value] = createSignal(1)
  let forms = [
    () => <shader src={createPaintShader(RED)} params={{ uTypo: 1 }} />,
    () => {
      let [src] = createSignal(createPaintShader(RED))
      return <shader src={src()} params={{ uTypo: 1 }} />
    },
    () => {
      let [src] = createSignal(createPaintShader(RED))
      return <shader params={{ uTypo: value() }} src={src()} />
    },
    () => {
      let [src] = createSignal(createPaintShader(RED))
      return <shader src={src()} textures={{ uTypo: target(RED) }} />
    },
  ]
  let messages = await mountErrors(app, forms)
  expect(messages.length).toBe(forms.length)
  for (let message of messages) expect(message).toContain("uTypo")
})
