// The runtime entry of @solidrt/3d (src/index.ts) holds no parser of an
// outside format: a source model or a capture is converted before the
// runtime (the asset build stage, `sol tool 3d/model`, `sol tool
// 3d/splat`), and the parsers stay on the build-time entries
// (@solidrt/3d/model, @solidrt/3d/splat; model-data.test.ts). The reader
// and the writer of the runtime's own containers stay. An app test: the
// entry imports the gui modules.

import { test, expect } from "@solidrt/test"
import * as runtime from "../src/index.ts"

// The parsers of outside formats, which only the build-time entries export.
const PARSERS = ["parseGltf", "loadGltf", "isGlb", "gltfExternalUris", "modelImageUses", "parseSplat"]
// What an app loads and builds a model with.
const MODEL_API = ["loadModel", "createModel", "decodeModel", "encodeModel", "transcodeModelImages"]

test("the runtime entry exports no source model or capture parser", async app => {
  await app.mount(() => <view width={8} height={8} />)
  let names = Object.keys(runtime)
  expect(PARSERS.filter(name => names.includes(name))).toEqual([])
  for (let name of MODEL_API) expect(typeof (runtime as Record<string, unknown>)[name]).toBe("function")
})
