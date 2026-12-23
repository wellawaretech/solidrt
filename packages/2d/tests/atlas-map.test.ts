// The build-time entry @solidrt/2d/atlas-map (src/atlas-map.ts) on parsed
// input: the TexturePacker hash, array and Phaser 3 forms and the Starling
// attributes of one sheet give one table, the trim and pivot rules of each format, the
// pivot spread for Adobe Animate runs, what the table drops, and one test
// per error, each naming the frame. Imported through the entry's path on
// the bare flux binary, which has no gui module: the entry loads without
// the runtime (`sol test packages/2d`).
import { expect, test } from "flux:test"
import { starlingFrames, texturePackerFrames } from "@solidrt/2d/atlas-map"
import type { FrameTable } from "@solidrt/2d/atlas-map"
import heroHash from "./fixtures/atlas/hero.json"
import heroArray from "./fixtures/atlas/hero-array.json"
import heroPhaser3 from "./fixtures/atlas/hero-phaser3.json"
import heroTable from "./fixtures/atlas/hero.frames.json"

// The <SubTexture> attributes of fixtures/atlas/hero.xml, as the tool hands
// them over.
const HERO_XML: Record<string, string>[] = [
  {
    name: "walk_01.png",
    x: "0",
    y: "0",
    width: "4",
    height: "4",
    frameX: "-2",
    frameY: "-1",
    frameWidth: "8",
    frameHeight: "8",
    pivotX: "4",
    pivotY: "8",
  },
  {
    name: "walk_02.png",
    x: "4",
    y: "0",
    width: "5",
    height: "3",
    frameX: "0",
    frameY: "-2",
    frameWidth: "8",
    frameHeight: "8",
    pivotX: "4",
    pivotY: "8",
  },
  { name: "arm.png", x: "10", y: "0", width: "4", height: "8", pivotX: "2", pivotY: "1" },
]

// One TexturePacker frame, plain unless changed.
let tp = (change: Record<string, unknown> = {}) => ({
  frame: { x: 0, y: 0, w: 4, h: 4 },
  rotated: false,
  trimmed: false,
  spriteSourceSize: { x: 0, y: 0, w: 4, h: 4 },
  sourceSize: { w: 4, h: 4 },
  ...change,
})

// A hash-form map of the given frames, on a 16 x 16 sheet.
let hash = (frames: Record<string, unknown>, rest: Record<string, unknown> = {}) => ({
  frames,
  meta: { size: { w: 16, h: 16 }, scale: "1" },
  ...rest,
})

// One Starling SubTexture, plain unless changed.
let st = (change: Record<string, string> = {}): Record<string, string> => ({
  name: "a",
  x: "0",
  y: "0",
  width: "4",
  height: "4",
  ...change,
})

let starling = (subTextures: Record<string, string>[], spreadPivots = false) =>
  starlingFrames({ imagePath: "sheet.png" }, subTextures, { spreadPivots })

// The table's names in its order (toEqual does not compare key order).
let names = (table: FrameTable) => Object.keys(table)

test("the atlas-map entry loads without the runtime", () => {
  expect(Flux.capabilities.includes("gpu")).toBe(false)
})

test("the hash form, the array form, the Phaser 3 form and the Starling map of one sheet give one table", () => {
  let fromHash = texturePackerFrames(heroHash)
  let fromArray = texturePackerFrames(heroArray)
  let fromPhaser3 = texturePackerFrames(heroPhaser3)
  let fromXml = starling(HERO_XML)
  for (let result of [fromHash, fromArray, fromPhaser3, fromXml]) {
    expect(result.frames).toEqual(heroTable)
    expect(names(result.frames)).toEqual(["walk_01.png", "walk_02.png", "arm.png"])
    expect(result.trimmed).toBe(2)
    expect(result.anchors).toBe(3)
    expect(result.spreadable).toBe(0)
  }
  // Only the hash fixture carries an animation list.
  expect(fromHash.dropped).toEqual(["1 animation"])
  expect(fromArray.dropped).toEqual([])
  expect(fromPhaser3.dropped).toEqual([])
  expect(fromXml.dropped).toEqual([])
})

test("the worked example: a trimmed frame with a bottom-center pivot, in both formats", () => {
  let expected = {
    x: 0,
    y: 0,
    w: 10,
    h: 10,
    anchorX: 0.5,
    anchorY: 1,
    trim: { x: 10, y: 10, w: 30, h: 30 },
  }
  let fromXml = starling([
    st({
      name: "f",
      width: "10",
      height: "10",
      frameX: "-10",
      frameY: "-10",
      frameWidth: "30",
      frameHeight: "30",
      pivotX: "15",
      pivotY: "30",
    }),
  ])
  expect(fromXml.frames).toEqual({ f: expected })
  let fromJson = texturePackerFrames(
    hash({
      f: tp({
        frame: { x: 0, y: 0, w: 10, h: 10 },
        trimmed: true,
        spriteSourceSize: { x: 10, y: 10, w: 10, h: 10 },
        sourceSize: { w: 30, h: 30 },
        pivot: { x: 0.5, y: 1 },
      }),
    }),
  )
  expect(fromJson.frames).toEqual({ f: expected })
  // The fixed key order of an entry, for a stable file.
  expect(JSON.stringify(fromJson.frames.f)).toBe(
    '{"x":0,"y":0,"w":10,"h":10,"anchorX":0.5,"anchorY":1,"trim":{"x":10,"y":10,"w":30,"h":30}}',
  )
})

test("an identity trim is left out, and trimmed: false ignores the boxes", () => {
  let result = texturePackerFrames(
    hash({
      whole: tp({ trimmed: true }),
      off: tp({
        trimmed: false,
        spriteSourceSize: { x: 1, y: 1, w: 4, h: 4 },
        sourceSize: { w: 8, h: 8 },
      }),
      // No `trimmed` key: Pixi's rule reads the boxes.
      implied: tp({
        trimmed: undefined,
        spriteSourceSize: { x: 1, y: 2, w: 4, h: 4 },
        sourceSize: { w: 8, h: 8 },
      }),
      bare: { frame: { x: 0, y: 0, w: 4, h: 4 } },
    }),
  )
  expect(result.frames).toEqual({
    whole: { x: 0, y: 0, w: 4, h: 4 },
    off: { x: 0, y: 0, w: 4, h: 4 },
    implied: { x: 0, y: 0, w: 4, h: 4, trim: { x: 1, y: 2, w: 8, h: 8 } },
    bare: { x: 0, y: 0, w: 4, h: 4 },
  })
  expect(result.trimmed).toBe(1)
  // Starling: a box of zero size is no trim; a box equal to the rect is
  // the identity; frameX of 0 writes 0, not -0.
  let xml = starling([
    st({ name: "zero", frameX: "-1", frameY: "-1", frameWidth: "0", frameHeight: "0" }),
    st({ name: "same", frameX: "0", frameY: "0", frameWidth: "4", frameHeight: "4" }),
    st({ name: "cut", frameX: "0", frameY: "-3", frameWidth: "4", frameHeight: "8" }),
  ])
  expect(xml.frames).toEqual({
    zero: { x: 0, y: 0, w: 4, h: 4 },
    same: { x: 0, y: 0, w: 4, h: 4 },
    cut: { x: 0, y: 0, w: 4, h: 4, trim: { x: 0, y: 3, w: 4, h: 8 } },
  })
  expect(Object.is(xml.frames.cut!.trim!.x, 0)).toBe(true)
  expect(xml.trimmed).toBe(1)
  // One side of 0 is no box either.
  expect(
    starling([st({ frameX: "0", frameY: "0", frameWidth: "0", frameHeight: "8" })]).frames.a,
  ).toEqual({ x: 0, y: 0, w: 4, h: 4 })
})

test("anchor comes before pivot, and a stated (0, 0) pivot stays", () => {
  let json = texturePackerFrames(
    hash({
      both: tp({ anchor: { x: 0.25, y: 0.75 }, pivot: { x: 1, y: 1 } }),
      corner: tp({ pivot: { x: 0, y: 0 } }),
    }),
  )
  expect(json.frames.both).toEqual({ x: 0, y: 0, w: 4, h: 4, anchorX: 0.25, anchorY: 0.75 })
  expect(json.frames.corner).toEqual({ x: 0, y: 0, w: 4, h: 4, anchorX: 0, anchorY: 0 })
  expect(json.anchors).toBe(2)
  let xml = starling([
    st({ pivotX: "0", pivotY: "0" }),
    st({ name: "outside", pivotX: "-2", pivotY: "6" }),
  ])
  expect(xml.frames.a).toEqual({ x: 0, y: 0, w: 4, h: 4, anchorX: 0, anchorY: 0 })
  // A pivot outside the box is valid: a fraction outside 0..1.
  expect(xml.frames.outside).toEqual({ x: 0, y: 0, w: 4, h: 4, anchorX: -0.5, anchorY: 1.5 })
})

test("the pivot spread copies a run's pivot, in pixels, only when asked", () => {
  let run = [
    st({
      name: "walk0001",
      frameX: "0",
      frameY: "0",
      frameWidth: "8",
      frameHeight: "8",
      pivotX: "4",
      pivotY: "8",
    }),
    st({ name: "walk0002", x: "4", frameX: "-2", frameY: "0", frameWidth: "8", frameHeight: "8" }),
    // Its own pivot stays.
    st({ name: "walk0003", x: "8", pivotX: "1", pivotY: "1" }),
    // A prefix match, as Starling's: the run's name is "walk".
    st({ name: "walker", x: "12" }),
    st({ name: "idle", y: "4" }),
  ]
  let off = starling(run)
  expect(off.spreadable).toBe(2)
  expect(off.frames.walk0002!.anchorX).toBe(undefined)
  expect(off.anchors).toBe(2)
  let on = starling(run, true)
  expect(on.spreadable).toBe(0)
  expect(on.anchors).toBe(4)
  // The pixel pivot over each frame's own untrimmed box.
  expect(on.frames.walk0002).toEqual({
    x: 4,
    y: 0,
    w: 4,
    h: 4,
    anchorX: 0.5,
    anchorY: 1,
    trim: { x: 2, y: 0, w: 8, h: 8 },
  })
  expect(on.frames.walker).toEqual({ x: 12, y: 0, w: 4, h: 4, anchorX: 1, anchorY: 2 })
  expect(on.frames.walk0003).toEqual({ x: 8, y: 0, w: 4, h: 4, anchorX: 0.25, anchorY: 0.25 })
  expect(on.frames.idle).toEqual({ x: 0, y: 4, w: 4, h: 4 })
  // No numbered name, no run.
  expect(
    starling([st({ name: "plain", pivotX: "1", pivotY: "1" }), st({ name: "plainer" })]).spreadable,
  ).toBe(0)
})

test("what the table has no place for is reported by kind", () => {
  let result = texturePackerFrames({
    frames: [
      { filename: "a", ...tp({ duration: 100, vertices: [[0, 0]], triangles: [[0, 1, 2]] }) },
      { filename: "b", ...tp({ duration: 100, borders: { x: 1, y: 1, w: 2, h: 2 } }) },
    ],
    animations: { idle: ["a"], run: ["b"] },
    meta: {
      size: { w: 4, h: 4 },
      scale: "0.5",
      frameTags: [{ name: "idle" }],
      slices: [{ name: "panel" }, { name: "button" }],
    },
  })
  expect(result.dropped).toEqual([
    "2 animations",
    "1 frame tag",
    "2 slices",
    "the frame durations",
    "the 9-slice borders",
    "the polygon meshes",
    'the scale "0.5"',
  ])
  expect(names(result.frames)).toEqual(["a", "b"])
})

test("a frame named __proto__ is a frame of the table", () => {
  let result = texturePackerFrames({ frames: [{ filename: "__proto__", ...tp() }] })
  expect(Object.keys(result.frames)).toEqual(["__proto__"])
  expect(Object.getPrototypeOf(result.frames)).toBe(Object.prototype)
  expect(JSON.parse(JSON.stringify(result.frames)).__proto__).toEqual({ x: 0, y: 0, w: 4, h: 4 })
})

test("a map that is not an atlas map, or holds several sheets, throws", () => {
  expect(() => texturePackerFrames([])).toThrow("Not an atlas map: the root is not a JSON object")
  expect(() => texturePackerFrames({ name: "x" })).toThrow(
    'Not an atlas map: no "frames" object or list',
  )
  expect(() => texturePackerFrames({ frames: "x" })).toThrow(
    'Not an atlas map: no "frames" object or list',
  )
  expect(() => texturePackerFrames({ frames: {}, meta: 1 })).toThrow('"meta" is not an object')
  expect(() =>
    texturePackerFrames({
      textures: [
        { image: "a.png", frames: [] },
        { image: "b.png", frames: [] },
      ],
    }),
  ).toThrow("The map lists 2 sheets (a multipack). Convert one map per sheet")
  expect(() => texturePackerFrames({ textures: [] })).toThrow(
    `Not an atlas map: "textures" is not a list of sheets`,
  )
  expect(() => texturePackerFrames({ textures: [3] })).toThrow(
    `Not an atlas map: "textures[0]" is not an object`,
  )
  expect(() => texturePackerFrames({ textures: [{ frames: [] }], frames: {} })).toThrow(
    `it states both "frames" and "textures"`,
  )
  expect(() =>
    texturePackerFrames(hash({}, { meta: { related_multi_packs: ["hero-1.json"] } })),
  ).toThrow("Convert one map per sheet")
  // An empty list is what a single sheet's export may write.
  expect(
    texturePackerFrames(hash({ a: tp() }, { meta: { related_multi_packs: [] } })).frames,
  ).toEqual({ a: { x: 0, y: 0, w: 4, h: 4 } })
  expect(() => texturePackerFrames(hash({}, { meta: { size: { w: 0, h: 4 } } }))).toThrow(
    '"meta.size" must be { w, h } above zero',
  )
})

test("the one sheet of the Phaser 3 form gives the sheet size and the scale", () => {
  let one = (sheet: Record<string, unknown>) =>
    texturePackerFrames({
      textures: [{ image: "a.png", frames: [{ filename: "a", ...tp() }], ...sheet }],
    })
  expect(one({}).frames).toEqual({ a: { x: 0, y: 0, w: 4, h: 4 } })
  expect(() => one({ size: { w: 2, h: 2 } })).toThrow(
    "Frame 'a' [0, 0, 4, 4] is not inside the 2 x 2 sheet the map states",
  )
  expect(() => one({ size: { w: 0, h: 2 } })).toThrow(
    '"textures[0].size" must be { w, h } above zero',
  )
  expect(one({ scale: 0.5 }).dropped).toEqual(["the scale 0.5"])
  expect(one({ scale: 1 }).dropped).toEqual([])
})

test("a map with no frames throws", () => {
  expect(() => texturePackerFrames(hash({}))).toThrow("The map has no frames")
  expect(() => texturePackerFrames({ frames: [] })).toThrow("The map has no frames")
  expect(() => texturePackerFrames({ textures: [{ frames: [] }] })).toThrow("The map has no frames")
  expect(() => starling([])).toThrow("The map has no frames")
})

test("names that read as integers come first, in ascending order; every other name keeps the map's order", () => {
  let result = texturePackerFrames({
    frames: ["walk", "10", "idle", "2", "07"].map((filename) => ({ filename, ...tp() })),
  })
  expect(names(result.frames)).toEqual(["2", "10", "walk", "idle", "07"])
  expect(
    names(starling(["walk", "10", "idle", "2", "07"].map((name) => st({ name }))).frames),
  ).toEqual(["2", "10", "walk", "idle", "07"])
})

// The length of a frame name or value no message quotes in full.
const LONG = 200_000

test("an error quotes a long name or value cut", () => {
  let long = "n".repeat(LONG)
  let messageOf = (body: () => unknown): string => {
    try {
      body()
    } catch (error) {
      return (error as Error).message
    }
    throw new Error("No error")
  }
  let messages = [
    messageOf(() => texturePackerFrames(hash({ [long]: tp({ rotated: true }) }))),
    messageOf(() =>
      texturePackerFrames({
        frames: [
          { filename: long, ...tp() },
          { filename: long, ...tp() },
        ],
      }),
    ),
    messageOf(() => texturePackerFrames(hash({ a: tp({ frame: { x: long } }) }))),
    messageOf(() => texturePackerFrames(hash({ a: tp() }, { meta: { size: { w: long } } }))),
    messageOf(() => starling([st({ name: long, width: "4" }), st({ name: "b", width: long })])),
    messageOf(() => starling([st({ name: long, rotated: "true" })])),
    messageOf(() => starling([st({ rotated: long })])),
    messageOf(() =>
      texturePackerFrames(hash({ a: tp() }, { meta: { size: { w: 16, h: 16 }, scale: long } })),
    ),
  ]
  for (let message of messages) {
    expect(message.length < 300).toBe(true)
    expect(message.includes("nnn...")).toBe(true)
  }
})

test("a name that is missing, empty or seen twice throws", () => {
  expect(() => texturePackerFrames({ frames: [tp()] })).toThrow("Frame 0 has no name")
  expect(() =>
    texturePackerFrames({
      frames: [
        { filename: "a", ...tp() },
        { filename: "", ...tp() },
      ],
    }),
  ).toThrow("Frame 1 has no name")
  expect(() =>
    texturePackerFrames({
      frames: [
        { filename: "a", ...tp() },
        { filename: "a", ...tp() },
      ],
    }),
  ).toThrow("Frame 'a' occurs twice in the map")
  expect(() => texturePackerFrames({ frames: { "": tp() } })).toThrow("Frame 0 has no name")
  expect(() => texturePackerFrames({ frames: { a: 3 } })).toThrow("Frame 'a' is not an object")
  expect(() => starling([st(), st({ name: undefined as unknown as string })])).toThrow(
    "Frame 1 has no name",
  )
  expect(() => starling([st(), st()])).toThrow("Frame 'a' occurs twice in the map")
})

test("a rect that is not four finite numbers, not above zero or outside the sheet throws", () => {
  expect(() => texturePackerFrames(hash({ a: tp({ frame: { x: 0, y: 0, w: 4 } }) }))).toThrow(
    `Frame 'a': "frame" must be { x, y, w, h } of finite numbers`,
  )
  expect(() =>
    texturePackerFrames(hash({ a: tp({ frame: { x: 0, y: 0, w: 4, h: Infinity } }) })),
  ).toThrow(`Frame 'a': "frame" must be`)
  expect(() =>
    texturePackerFrames(hash({ a: tp({ frame: { x: -1, y: 0, w: 4, h: 4 } }) })),
  ).toThrow("Frame 'a' has a negative position (-1, 0)")
  expect(() => texturePackerFrames(hash({ a: tp({ frame: { x: 0, y: 0, w: 0, h: 4 } }) }))).toThrow(
    "Frame 'a' has the size 0 x 4, which is not above zero",
  )
  expect(() =>
    texturePackerFrames(hash({ a: tp({ frame: { x: 14, y: 0, w: 4, h: 4 } }) })),
  ).toThrow("Frame 'a' [14, 0, 4, 4] is not inside the 16 x 16 sheet the map states")
  // Without a stated size, no sheet check.
  expect(
    texturePackerFrames({ frames: { a: tp({ frame: { x: 14, y: 0, w: 4, h: 4 } }) } }).frames.a!.x,
  ).toBe(14)
  expect(() => starling([st({ y: "-2" })])).toThrow("Frame 'a' has a negative position (0, -2)")
  expect(() => starling([st({ height: "0" })])).toThrow("Frame 'a' has the size 4 x 0")
})

test("an XML number that is empty, not a number or missing throws", () => {
  expect(() => starling([st({ x: "" })])).toThrow(`Frame 'a': "x" is not a finite number: ""`)
  expect(() => starling([st({ width: "four" })])).toThrow(
    `Frame 'a': "width" is not a finite number: "four"`,
  )
  expect(() => starling([st({ width: "0x10" })])).toThrow(
    `Frame 'a': "width" is not a finite number: "0x10"`,
  )
  expect(() =>
    starling([st({ frameX: "1px", frameY: "0", frameWidth: "8", frameHeight: "8" })]),
  ).toThrow(`Frame 'a': "frameX" is not a finite number`)
  let noHeight = st()
  delete noHeight.height
  expect(() => starling([noHeight])).toThrow(`Frame 'a' has no "height"`)
  // Spaces around a number and an exponent are numbers.
  expect(starling([st({ x: " 2 ", y: "1e0" })]).frames.a).toEqual({ x: 2, y: 1, w: 4, h: 4 })
})

test("a rotated frame throws, naming the frame", () => {
  expect(() => texturePackerFrames(hash({ arm_upper: tp({ rotated: true }) }))).toThrow(
    "Frame 'arm_upper' is rotated. Export the sheet without rotation",
  )
  expect(() => starling([st({ name: "arm_upper", rotated: "TRUE" })])).toThrow(
    "Frame 'arm_upper' is rotated. Export the sheet without rotation",
  )
  expect(starling([st({ rotated: "false" })]).frames.a).toEqual({ x: 0, y: 0, w: 4, h: 4 })
})

test("a trim that is not numbers, or a crop outside its source box, throws", () => {
  expect(() =>
    texturePackerFrames(hash({ a: tp({ trimmed: true, spriteSourceSize: { x: "1", y: 0 } }) })),
  ).toThrow(`Frame 'a': "spriteSourceSize" must be { x, y }`)
  expect(() =>
    texturePackerFrames(hash({ a: tp({ trimmed: true, sourceSize: { w: 8 } }) })),
  ).toThrow(`Frame 'a': "sourceSize" must be { w, h }`)
  expect(() =>
    texturePackerFrames(
      hash({
        a: tp({
          trimmed: true,
          spriteSourceSize: { x: 6, y: 0, w: 4, h: 4 },
          sourceSize: { w: 8, h: 8 },
        }),
      }),
    ),
  ).toThrow("Frame 'a': the 4 x 4 crop at (6, 0) is not inside its 8 x 8 source box")
  // A positive frameX is a crop left of its box (Phaser's Math.abs would
  // hide it).
  expect(() =>
    starling([st({ frameX: "2", frameY: "0", frameWidth: "8", frameHeight: "8" })]),
  ).toThrow("Frame 'a': the 4 x 4 crop at (-2, 0) is not inside its 8 x 8 source box")
  expect(() => starling([st({ frameWidth: "8" })])).toThrow(
    `Frame 'a' states "frameWidth" without "frameHeight"`,
  )
  // The crop offset without its box.
  expect(() => starling([st({ frameX: "-1", frameY: "0" })])).toThrow(
    `Frame 'a' states "frameX" and "frameY" without "frameWidth" and "frameHeight"`,
  )
  // A frame that says it is trimmed has both boxes.
  expect(() =>
    texturePackerFrames(hash({ a: tp({ trimmed: true, sourceSize: undefined }) })),
  ).toThrow(`Frame 'a' is trimmed but has no "sourceSize"`)
  expect(() =>
    texturePackerFrames(hash({ a: tp({ trimmed: true, spriteSourceSize: undefined }) })),
  ).toThrow(`Frame 'a' is trimmed but has no "spriteSourceSize"`)
})

test("rotated and trimmed that are not booleans throw, naming the frame", () => {
  // Pixi and Phaser read a truthy "rotated" as rotated: here it is an error.
  expect(() => texturePackerFrames(hash({ a: tp({ rotated: "true" }) }))).toThrow(
    `Frame 'a': "rotated" must be true or false, got "true"`,
  )
  expect(() => texturePackerFrames(hash({ a: tp({ rotated: 1 }) }))).toThrow(
    `Frame 'a': "rotated" must be true or false, got 1`,
  )
  expect(() => texturePackerFrames(hash({ a: tp({ rotated: null }) }))).toThrow(
    `Frame 'a': "rotated" must be true or false, got null`,
  )
  expect(() => texturePackerFrames(hash({ a: tp({ trimmed: "false" }) }))).toThrow(
    `Frame 'a': "trimmed" must be true or false, got "false"`,
  )
  // Absent is not rotated and not stated as trimmed.
  expect(
    texturePackerFrames(hash({ a: tp({ rotated: undefined, trimmed: undefined }) })).frames.a,
  ).toEqual({ x: 0, y: 0, w: 4, h: 4 })
})

test("one trim box without the other throws unless trimmed is false", () => {
  expect(() =>
    texturePackerFrames(hash({ a: tp({ trimmed: undefined, sourceSize: undefined }) })),
  ).toThrow(`Frame 'a' states "spriteSourceSize" without "sourceSize"`)
  expect(() =>
    texturePackerFrames(hash({ a: tp({ trimmed: undefined, spriteSourceSize: undefined }) })),
  ).toThrow(`Frame 'a' states "sourceSize" without "spriteSourceSize"`)
  // trimmed: false reads no box, so a lone one is not looked at.
  expect(
    texturePackerFrames(hash({ a: tp({ trimmed: false, sourceSize: undefined }) })).frames.a,
  ).toEqual({ x: 0, y: 0, w: 4, h: 4 })
})

test("a source box of size 0 is no trim, but its offset must still be numbers; a negative size throws", () => {
  expect(() =>
    starling([st({ frameX: "abc", frameY: "0", frameWidth: "0", frameHeight: "0" })]),
  ).toThrow(`Frame 'a': "frameX" is not a finite number: "abc"`)
  expect(() =>
    starling([st({ frameX: "0", frameY: "-", frameWidth: "0", frameHeight: "0" })]),
  ).toThrow(`Frame 'a': "frameY" is not a finite number: "-"`)
  expect(() =>
    starling([st({ frameX: "0", frameY: "0", frameWidth: "-8", frameHeight: "8" })]),
  ).toThrow("Frame 'a' has the source box size -8 x 8, which is below zero")
})

// How long a conversion of a crafted map may take. A one-sided bound, set
// far from both sides: the linear reads here take from a few milliseconds
// to about a second (release flux, a desktop), so a runner many times
// slower still passes; the quadratic forms they replace take about five
// minutes (Starling's pivot spread) to hours (the backtracking patterns)
// on these sizes, and a slower machine only takes longer. A ratio of two
// sizes (N against 2N) was rejected: a load spike in either run of a
// shared runner flips it.
const CRAFTED_MAP_MS = 20_000

// The length of the crafted values: a map of about 400 KB.
const CRAFTED = 400_000

// The frames of the crafted spread map, half of them pivoted runs that
// start no other name.
const CRAFTED_FRAMES = 100_000

test("a long value that nearly reads as a number, a long name that nearly ends in a run number, or many pivoted runs, converts in linear time", () => {
  let digits = "1".repeat(CRAFTED)
  let cases: [string, () => unknown][] = [
    // A number attribute of digits that ends in a letter.
    [
      "number",
      () => expect(() => starling([st({ x: `${digits}x` })])).toThrow(`"x" is not a finite number`),
    ],
    // A pivoted frame whose name only nearly ends in digits: the run
    // name is looked for on every pivoted frame, for the hint.
    [
      "run name",
      () => {
        let named = st({ name: `a${digits}x`, pivotX: "1", pivotY: "1" })
        expect(starling([named, st({ name: "b" })]).spreadable).toBe(0)
      },
    ],
    // Many pivoted runs: Starling's spread pairs each pivot with every
    // frame.
    [
      "pivot spread",
      () => {
        let frames: Record<string, string>[] = []
        for (let i = 0; i < CRAFTED_FRAMES; i++) {
          frames.push(
            i % 2 === 0 ? st({ name: `p${i}_1`, pivotX: "1", pivotY: "1" }) : st({ name: `q${i}` }),
          )
        }
        expect(starling(frames, true).anchors).toBe(CRAFTED_FRAMES / 2)
      },
    ],
  ]
  for (let [what, body] of cases) {
    let start = performance.now()
    body()
    let spent = performance.now() - start
    expect(`${what}: ${spent < CRAFTED_MAP_MS}`).toBe(`${what}: true`)
  }
  // A number longer than any a packer writes is an error, even when it is
  // one.
  expect(() => starling([st({ x: "1".repeat(40) })])).toThrow(`"x" is not a finite number`)
  expect(starling([st({ x: "1.2345678901234567e-123" })]).frames.a!.x).toBe(1.2345678901234567e-123)
})

test("the pivot spread takes each frame's first run in document order, among all runs that start its name", () => {
  let result = starling(
    [
      st({ name: "walk_a1", x: "0", pivotX: "1", pivotY: "0" }),
      st({ name: "w1", x: "4", pivotX: "2", pivotY: "0" }),
      st({ name: "walk_a2", x: "8" }),
      st({ name: "walk_b", x: "12" }),
      st({ name: "x", x: "0", y: "4" }),
      // A frame named as a run's name is in the run.
      st({ name: "walk_a", x: "4", y: "4" }),
      // An all-digit name's run is its first character (Starling's pattern).
      st({ name: "123", x: "8", y: "4", pivotX: "3", pivotY: "0" }),
      st({ name: "14", x: "12", y: "4" }),
    ],
    true,
  )
  let anchors = Object.fromEntries(
    Object.entries(result.frames).map(([name, entry]) => [name, entry.anchorX]),
  )
  // walk_a2 and walk_a are in walk_a1's run (walk_a, first) and in w1's
  // (w); walk_b only in w1's.
  expect(anchors).toEqual({
    "14": 0.75,
    "123": 0.75,
    walk_a1: 0.25,
    w1: 0.5,
    walk_a2: 0.25,
    walk_b: 0.5,
    x: undefined,
    walk_a: 0.25,
  })
})

test("a pivot that is not two finite numbers throws", () => {
  expect(() => texturePackerFrames(hash({ a: tp({ pivot: { x: 0.5 } }) }))).toThrow(
    `Frame 'a': "pivot" must be { x, y } of finite numbers`,
  )
  expect(() => texturePackerFrames(hash({ a: tp({ anchor: { x: 0.5, y: null } }) }))).toThrow(
    `Frame 'a': "anchor" must be { x, y }`,
  )
  expect(() => starling([st({ pivotY: "3" })])).toThrow(
    `Frame 'a' states "pivotY" without "pivotX"`,
  )
  expect(() => starling([st({ pivotX: "3", pivotY: "-" })])).toThrow(
    `Frame 'a': "pivotY" is not a finite number: "-"`,
  )
})

// A number past the largest double, as a map's text writes it: Number and
// JSON.parse both read it as Infinity.
const OVERFLOW = "1e999"

test("every XML number is finite: 1e999 in any numeric attribute throws, naming it", () => {
  // Each attribute on a frame that is valid without it.
  let trimmed = { frameX: "0", frameY: "0", frameWidth: "8", frameHeight: "8" }
  let pivoted = { pivotX: "1", pivotY: "1" }
  let sites: [string, Record<string, string>][] = [
    ["x", {}],
    ["y", {}],
    ["width", {}],
    ["height", {}],
    ["frameX", trimmed],
    ["frameY", trimmed],
    ["frameWidth", trimmed],
    ["frameHeight", trimmed],
    ["pivotX", pivoted],
    ["pivotY", pivoted],
  ]
  for (let [key, base] of sites) {
    for (let text of [OVERFLOW, `-${OVERFLOW}`]) {
      expect(() => starling([st({ ...base, [key]: text })])).toThrow(
        `Frame 'a': "${key}" is not a finite number: "${text}"`,
      )
    }
  }
})

test("a number derived from finite ones is finite too: a pivot over a tiny box throws", () => {
  // The rect as the box.
  expect(() => starling([st({ width: "1e-300", pivotX: "1e300", pivotY: "0" })])).toThrow(
    "Frame 'a': the pivot (1e+300, 0) over the 1e-300 x 4 source box is not a finite fraction",
  )
  // The trim's box.
  expect(() =>
    starling([
      st({
        frameX: "0",
        frameY: "0",
        frameWidth: "4",
        frameHeight: "1e-300",
        height: "1e-300",
        pivotX: "0",
        pivotY: "1e300",
      }),
    ]),
  ).toThrow("is not a finite fraction")
  // A copied pivot over the frame it is copied to.
  expect(() =>
    starling(
      [
        st({ name: "run1", pivotX: "1e300", pivotY: "0", width: "1e300" }),
        st({ name: "run2", width: "1e-300" }),
      ],
      true,
    ),
  ).toThrow("Frame 'run2': the pivot (1e+300, 0) over the 1e-300 x 4 source box")
  // Sums that overflow fail the bound they are checked against.
  expect(() =>
    texturePackerFrames(hash({ a: tp({ frame: { x: 1e308, y: 0, w: 1e308, h: 4 } }) })),
  ).toThrow("Frame 'a' [1e+308, 0, 1e+308, 4] is not inside the 16 x 16 sheet")
  expect(() =>
    texturePackerFrames({
      frames: {
        a: tp({
          frame: { x: 0, y: 0, w: 1e308, h: 4 },
          trimmed: true,
          spriteSourceSize: { x: 1e308, y: 0 },
          sourceSize: { w: 1e308, h: 4 },
        }),
      },
    }),
  ).toThrow("is not inside its 1e+308 x 4 source box")
})

test("every JSON number is finite: 1e999 in any field throws, naming the field", () => {
  // JSON.parse reads 1e999 as Infinity; JSON would write it back as null.
  let inf = JSON.parse(OVERFLOW) as number
  let cases: [Record<string, unknown>, string][] = [
    ...(["x", "y", "w", "h"] as const).map(
      (f): [Record<string, unknown>, string] => [
        hash({ a: tp({ frame: { x: 0, y: 0, w: 4, h: 4, [f]: inf } }) }),
        `Frame 'a': "frame" must be { x, y, w, h } of finite numbers; its "${f}" is Infinity`,
      ],
    ),
    ...(["x", "y"] as const).map((f): [Record<string, unknown>, string] => [
      hash({ a: tp({ trimmed: true, spriteSourceSize: { x: 0, y: 0, [f]: inf } }) }),
      `Frame 'a': "spriteSourceSize" must be { x, y } of finite numbers; its "${f}" is Infinity`,
    ]),
    ...(["w", "h"] as const).map((f): [Record<string, unknown>, string] => [
      hash({ a: tp({ trimmed: true, sourceSize: { w: 4, h: 4, [f]: inf } }) }),
      `Frame 'a': "sourceSize" must be { w, h } of finite numbers; its "${f}" is Infinity`,
    ]),
    ...(["pivot", "anchor"] as const).flatMap((key) =>
      (["x", "y"] as const).map((f): [Record<string, unknown>, string] => [
        hash({ a: tp({ [key]: { x: 0, y: 0, [f]: -inf } }) }),
        `Frame 'a': "${key}" must be { x, y } of finite numbers; its "${f}" is -Infinity`,
      ]),
    ),
    [
      hash({ a: tp() }, { meta: { size: { w: inf, h: 16 } } }),
      `The sheet: "meta.size" must be { w, h } of finite numbers; its "w" is Infinity`,
    ],
    [
      { textures: [{ size: { w: 16, h: inf }, frames: [{ filename: "a", ...tp() }] }] },
      `The sheet: "textures[0].size" must be { w, h } of finite numbers; its "h" is Infinity`,
    ],
    [
      hash({ a: tp() }, { meta: { scale: inf } }),
      `The sheet's "meta.scale" must be a finite number, got Infinity`,
    ],
  ]
  for (let [map, message] of cases) expect(() => texturePackerFrames(map)).toThrow(message)
})

test("the scale is read as a number or as decimal text, and nothing else", () => {
  let scaled = (scale: unknown) => texturePackerFrames(hash({ a: tp() }, { meta: { scale } }))
  expect(scaled("1").dropped).toEqual([])
  expect(scaled(" 1.0 ").dropped).toEqual([])
  expect(scaled(2).dropped).toEqual(["the scale 2"])
  // Number() would read each of these as 1 or 0, or as Infinity.
  for (let [scale, shown] of [
    ["0x1", `"0x1"`],
    ["", `""`],
    [true, "true"],
    [[1], "[1]"],
    [OVERFLOW, `"${OVERFLOW}"`],
    ["1".repeat(40), `"${"1".repeat(40)}"`],
  ] as [unknown, string][]) {
    expect(() => scaled(scale)).toThrow(
      `The sheet's "meta.scale" must be a finite number, got ${shown}`,
    )
  }
})

test("an XML flag is true or false in any case; anything else throws", () => {
  expect(starling([st({ rotated: " FALSE " })]).frames.a).toEqual({ x: 0, y: 0, w: 4, h: 4 })
  expect(starling([st({ rotated: "False" })]).frames.a).toEqual({ x: 0, y: 0, w: 4, h: 4 })
  expect(() => starling([st({ rotated: "True" })])).toThrow("Frame 'a' is rotated")
  for (let text of ["1", "0", "yes", "no", "", "ture", "true1"]) {
    expect(() => starling([st({ rotated: text })])).toThrow(
      `Frame 'a': "rotated" must be true or false, got ${JSON.stringify(text)}`,
    )
  }
})

test("a pair is both or neither, in every pair of both formats", () => {
  // XML: each half of each pair, alone.
  let halves: [Record<string, string>, string, string][] = [
    [{ frameWidth: "8" }, "frameWidth", "frameHeight"],
    [{ frameHeight: "8" }, "frameHeight", "frameWidth"],
    [{ frameWidth: "8", frameHeight: "8", frameX: "-1" }, "frameX", "frameY"],
    [{ frameWidth: "8", frameHeight: "8", frameY: "-1" }, "frameY", "frameX"],
    [{ frameWidth: "0", frameHeight: "0", frameX: "0" }, "frameX", "frameY"],
    [{ frameY: "-1" }, "frameY", "frameX"],
    [{ pivotX: "1" }, "pivotX", "pivotY"],
    [{ pivotY: "1" }, "pivotY", "pivotX"],
  ]
  for (let [attrs, stated, missing] of halves) {
    expect(() => starling([st(attrs)])).toThrow(
      `Frame 'a' states "${stated}" without "${missing}"`,
    )
  }
  // A box without its offset sits at (0, 0), as Starling reads it.
  expect(starling([st({ frameWidth: "8", frameHeight: "8" })]).frames.a).toEqual({
    x: 0,
    y: 0,
    w: 4,
    h: 4,
    trim: { x: 0, y: 0, w: 8, h: 8 },
  })
  // JSON: a pair is an object, read whole.
  let jsonHalves: [Record<string, unknown>, string][] = [
    [
      { trimmed: true, spriteSourceSize: { y: 1 } },
      `"spriteSourceSize" must be { x, y } of finite numbers; its "x" is undefined`,
    ],
    [
      { trimmed: true, sourceSize: { w: 4 } },
      `"sourceSize" must be { w, h } of finite numbers; its "h" is undefined`,
    ],
    [{ pivot: { y: 1 } }, `"pivot" must be { x, y } of finite numbers; its "x" is undefined`],
    [{ anchor: { x: 1 } }, `"anchor" must be { x, y } of finite numbers; its "y" is undefined`],
  ]
  for (let [change, message] of jsonHalves)
    expect(() => texturePackerFrames(hash({ a: tp(change) }))).toThrow(`Frame 'a': ${message}`)
})

test("a hash map's names are its own keys: a name that Object.prototype holds is a frame like any", () => {
  let map = JSON.parse(
    `{"frames": {"constructor": ${JSON.stringify(tp())}, "toString": ${JSON.stringify(tp())}, "__proto__": ${JSON.stringify(tp())}}}`,
  )
  let result = texturePackerFrames(map)
  expect(names(result.frames)).toEqual(["constructor", "toString", "__proto__"])
  expect(Object.getPrototypeOf(result.frames)).toBe(Object.prototype)
})

// How deep the crafted value of the quoting test nests: deeper than the
// stack JSON.stringify and String recurse on.
const DEEP = 100_000

test("quoting a value never throws: one too deep for JSON and String is a fixed phrase", () => {
  let deep: unknown = []
  for (let i = 0; i < DEEP; i++) deep = [deep]
  let phrase = "(a value that cannot be quoted)"
  expect(() => texturePackerFrames(hash({ a: tp({ frame: deep }) }))).toThrow(
    `Frame 'a': "frame" must be { x, y, w, h } of finite numbers, got ${phrase}`,
  )
  expect(() => texturePackerFrames(hash({ a: tp({ pivot: { x: 0, y: deep } }) }))).toThrow(
    `Frame 'a': "pivot" must be { x, y } of finite numbers; its "y" is ${phrase}`,
  )
  expect(() => texturePackerFrames(hash({ a: tp({ rotated: deep }) }))).toThrow(
    `Frame 'a': "rotated" must be true or false, got ${phrase}`,
  )
  expect(() => texturePackerFrames(hash({ a: tp() }, { meta: { scale: deep } }))).toThrow(
    `The sheet's "meta.scale" must be a finite number, got ${phrase}`,
  )
})

// The message of what `body` throws.
function thrown(body: () => unknown): string {
  try {
    body()
  } catch (error) {
    return (error as Error).message
  }
  throw new Error("No error")
}

test("a frame or sheet name the reader does not know is reported, counted, the first three quoted", () => {
  // XML: frame attributes, then the root's, each in first-seen order.
  let xml = starlingFrames({ imagePath: "a.png", width: "16", height: "8", "xmlns:s": "urn:s" }, [
    st({ tag: "run", z: "1" }),
    st({ name: "b", z: "2", "s:duration": "100", depth: "0", layer: "top" }),
  ])
  expect(xml.frames.a).toEqual({ x: 0, y: 0, w: 4, h: 4 })
  expect(xml.dropped).toEqual([
    '5 frame attributes ("tag", "z", "s:duration" and 2 more)',
    '3 sheet attributes ("width", "height", "xmlns:s")',
  ])
  // JSON: frame fields, then the root's, meta's and the Phaser 3 sheet's,
  // with their place in front.
  let json = texturePackerFrames(
    hash(
      { a: tp({ tag: "run", filename: "a" }) },
      { meta: { size: { w: 16, h: 16 }, mode: 1 }, extra: true },
    ),
  )
  expect(json.frames.a).toEqual({ x: 0, y: 0, w: 4, h: 4 })
  // `filename` belongs to the array form; in the hash form the key is the
  // name.
  expect(json.dropped).toEqual([
    '2 frame fields ("tag", "filename")',
    '2 sheet fields ("extra", "meta.mode")',
  ])
  let phaser3 = texturePackerFrames({
    textures: [{ image: "a.png", frames: [{ filename: "a", ...tp() }], depth: 1 }],
    meta: { app: "x", size: { w: 1, h: 1 } },
  })
  // In the Phaser 3 form the sheet's size is textures[0]'s; meta's is not
  // read, so it is reported.
  expect(phaser3.dropped).toEqual(['2 sheet fields ("meta.size", "textures[0].depth")'])
  // A known name is never reported: the fixtures report nothing but their
  // animation list.
  expect(starling(HERO_XML).dropped).toEqual([])
  expect(texturePackerFrames(heroArray).dropped).toEqual([])
  expect(texturePackerFrames(heroPhaser3).dropped).toEqual([])
})

test("a known name in another case or behind a namespace prefix is an error naming both", () => {
  let hint = "; a name is written in its own case"
  let xmlHint = `${hint}, with no namespace prefix`
  for (let [attrs, written, meant] of [
    [{ Rotated: "true" }, "Rotated", "rotated"],
    [{ pivotx: "1", pivotY: "1" }, "pivotx", "pivotX"],
    [{ PivotX: "1", PivotY: "1" }, "PivotX", "pivotX"],
    [{ "s:rotated": "true" }, "s:rotated", "rotated"],
    [{ "S:FRAMEWIDTH": "8" }, "S:FRAMEWIDTH", "frameWidth"],
    [{ NAME: "b" }, "NAME", "name"],
  ] as [Record<string, string>, string, string][]) {
    expect(() => starling([st(attrs)])).toThrow(
      `Frame 'a': the attribute "${written}" is not "${meant}"${xmlHint}`,
    )
  }
  let roots: Record<string, string>[] = [{ ImagePath: "a.png" }, { "s:imagePath": "a.png" }]
  for (let root of roots) {
    let written = Object.keys(root)[0]
    expect(() => starlingFrames(root, [st()])).toThrow(
      `The sheet: the attribute "${written}" is not "imagePath"${xmlHint}`,
    )
  }
  expect(() => texturePackerFrames(hash({ a: tp({ Rotated: true }) }))).toThrow(
    `Frame 'a': the field "Rotated" is not "rotated"${hint}`,
  )
  expect(() => texturePackerFrames(hash({ a: tp({ Anchor: { x: 0, y: 0 } }) }))).toThrow(
    `Frame 'a': the field "Anchor" is not "anchor"${hint}`,
  )
  expect(() => texturePackerFrames({ Frames: { a: tp() } })).toThrow(
    `The sheet: the field "Frames" is not "frames"${hint}`,
  )
  expect(() => texturePackerFrames(hash({ a: tp() }, { meta: { Size: { w: 1, h: 1 } } }))).toThrow(
    `The sheet: the field "meta.Size" is not "meta.size"${hint}`,
  )
  expect(() =>
    texturePackerFrames({ textures: [{ Scale: 2, frames: [{ filename: "a", ...tp() }] }] }),
  ).toThrow(`The sheet: the field "textures[0].Scale" is not "textures[0].scale"${hint}`)
  // JSON has no namespace prefix: a field with a colon is a name of its own.
  expect(texturePackerFrames(hash({ a: tp({ "s:rotated": true }) })).dropped).toEqual([
    '1 frame field ("s:rotated")',
  ])
})

test("a reported or erroneous name is quoted cut and escaped", () => {
  let long = "n".repeat(LONG)
  let reported = starling([st({ [long]: "1" })]).dropped[0]!
  expect(reported.length < 300).toBe(true)
  expect(reported.includes("nnn...")).toBe(true)
  expect(texturePackerFrames(hash({ a: tp({ "x\u001b[2J": 1 }) })).dropped).toEqual([
    '1 frame field ("x\\u001b[2J")',
  ])
})

// Every character a message must not print raw.
const RAW_CONTROL = /[\u0000-\u001f\u007f-\u009f\u2028\u2029]/

test("a quoted name or value prints on one line: its control characters are escaped", () => {
  let name = "a\u001b[31m\u0007\nforged: ok\u007f\u0085\u2028\u2029"
  let messages = [
    thrown(() => texturePackerFrames(hash({ [name]: tp({ rotated: true }) }))),
    thrown(() =>
      texturePackerFrames({
        frames: [
          { filename: name, ...tp() },
          { filename: name, ...tp() },
        ],
      }),
    ),
    thrown(() => starling([st({ name, rotated: "true" })])),
    thrown(() => starling([st({ rotated: name })])),
    thrown(() => starling([st({ x: "\u2028" })])),
    thrown(() => texturePackerFrames(hash({ a: tp({ rotated: name }) }))),
    thrown(() => texturePackerFrames(hash({ a: tp() }, { meta: { scale: name } }))),
  ]
  for (let message of messages) expect(RAW_CONTROL.test(message)).toBe(false)
  expect(messages[0]).toBe(
    "Frame 'a\\u001b[31m\\u0007\\nforged: ok\\u007f\\u0085\\u2028\\u2029' is rotated. Export the sheet without rotation",
  )
  expect(messages[5]).toBe(
    `Frame 'a': "rotated" must be true or false, got "a\\u001b[31m\\u0007\\nforged: ok\\u007f\\u0085\\u2028\\u2029"`,
  )
})

test("spacing around a value is space, tab, CR and LF only, as XML says", () => {
  expect(starling([st({ x: " \t1\r\n", rotated: "\n false\t" })]).frames.a).toEqual({
    x: 1,
    y: 0,
    w: 4,
    h: 4,
  })
  expect(texturePackerFrames(hash({ a: tp() }, { meta: { scale: "\t1\n" } })).dropped).toEqual([])
  // JS's trim also takes these; neither format counts them as spacing.
  for (let space of ["\u00a0", "\u3000", "\u2028", "\u2029", "\ufeff", "\u000b", "\u000c"]) {
    expect(() => starling([st({ x: `${space}1` })])).toThrow(
      `Frame 'a': "x" is not a finite number`,
    )
    expect(() => starling([st({ rotated: `${space}true` })])).toThrow(
      `Frame 'a': "rotated" must be true or false`,
    )
    expect(() => texturePackerFrames(hash({ a: tp() }, { meta: { scale: `1${space}` } }))).toThrow(
      `The sheet's "meta.scale" must be a finite number`,
    )
  }
})

// -0 and 0 differ only to Object.is (toEqual and === take them as equal).
let isPositiveZero = (value: unknown) => Object.is(value, 0)

test("the table never holds -0: a -0 of the map, or a quotient that underflows, reads as 0", () => {
  let xml = starling([
    st({
      x: "-0",
      y: "-0.0",
      frameX: "-0",
      frameY: "-2",
      frameWidth: "8",
      frameHeight: "8",
      pivotX: "-0",
      pivotY: "-0",
    }),
    st({ name: "b", x: "4", pivotX: "-5e-324", pivotY: "0" }),
  ])
  let a = xml.frames.a!
  let b = xml.frames.b!
  for (let value of [a.x, a.y, a.anchorX, a.anchorY, a.trim!.x, b.anchorX])
    expect(isPositiveZero(value)).toBe(true)
  let json = texturePackerFrames(
    JSON.parse(
      `{"frames": {"a": {"frame": {"x": -0, "y": -0, "w": 4, "h": 4}, "spriteSourceSize": {"x": -0, "y": 1}, "sourceSize": {"w": 8, "h": 8}, "pivot": {"x": -0, "y": -0.0}}}, "meta": {"size": {"w": 16, "h": 16}, "scale": -0}}`,
    ),
  )
  let j = json.frames.a!
  for (let value of [j.x, j.y, j.anchorX, j.anchorY, j.trim!.x])
    expect(isPositiveZero(value)).toBe(true)
})

test("the Phaser 3 form's sheet takes its frames as a list or as a hash", () => {
  let one = (frames: unknown) => texturePackerFrames({ textures: [{ image: "a.png", frames }] })
  expect(one([{ filename: "a", ...tp() }]).frames).toEqual({ a: { x: 0, y: 0, w: 4, h: 4 } })
  expect(one({ a: tp() }).frames).toEqual({ a: { x: 0, y: 0, w: 4, h: 4 } })
})

test("a DragonBones texture map gives its table: Starling's trim rule, no anchors, an error per bad frame", async () => {
  let { dragonBonesFrames } = await import("@solidrt/2d/atlas-map")
  let map = (await import("./fixtures/skeleton/rig_tex.json")).default
  let result = dragonBonesFrames(map)
  expect(result.frames).toEqual({
    torso: { x: 0, y: 0, w: 8, h: 8 },
    hand: { x: 8, y: 0, w: 4, h: 4, trim: { x: 1, y: 1, w: 6, h: 6 } },
    limb: { x: 12, y: 0, w: 4, h: 16 },
  })
  expect(result.trimmed).toBe(1)
  expect(result.anchors).toBe(0)
  expect(result.dropped).toEqual([])
  let failing = (edit: (m: any) => void, needle: string) => {
    let copy = JSON.parse(JSON.stringify(map))
    edit(copy)
    let message = ""
    try {
      dragonBonesFrames(copy)
    } catch (e) {
      message = (e as Error).message
    }
    expect(message).toContain(needle)
  }
  failing(m => (m.SubTexture[0].rotated = true), "Frame 'torso' is rotated")
  failing(m => (m.SubTexture[1].frameWidth = undefined), `Frame 'hand' states "frameHeight" without "frameWidth"`)
  failing(m => (m.SubTexture[2].x = "12"), `Frame 'limb': "SubTexture" must be { x, y, width, height }`)
  failing(m => (m.SubTexture[2].width = 99), "is not inside the 16 x 16 sheet")
  failing(m => (m.SubTexture = []), "The map has no frames")
  failing(m => (m.SubTexture[0].Rotated = false), `the field "Rotated" is not "rotated"`)
  let unknown = JSON.parse(JSON.stringify(map))
  unknown.SubTexture[0].tag = "x"
  expect(dragonBonesFrames(unknown).dropped).toEqual(['1 frame field ("tag")'])
})
