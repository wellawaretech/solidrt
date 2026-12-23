// sol tool 2d/atlas (tools/atlas.ts) as a user meets it: run under bun
// through flux:subprocess, in both forms. The hand-run form converts the
// four fixture maps of one sheet (TexturePacker hash, array and Phaser 3,
// Starling XML) to the fixture table, reads the text encodings an XML map
// may declare and rejects bytes they do not allow, names its output by
// default, ends a bad map in exit 1 with the file named and no output,
// and converts a crafted map within a bound; the converting form
// reads a request file, writes the table and the result, applies its
// options and rejects an unknown one. The tool's declaration passes the
// contract's check, and no runtime entry of the package bundles the
// mapping module or the skeleton readers. Files are written in the test host's sandbox (the cwd,
// emptied before every engine) and removed again at the end of each test.
import { expect, test } from "flux:test"
import { file, realpath } from "flux:fs"
import { join } from "flux:path"
import { command, which } from "flux:subprocess"
import { CONVERT_VERSION, convertResult, toolDeclaration } from "@solidrt/core/convert"
import { packageDir, runCommand, type Run } from "../../cli/tests/run-harness.ts"

// How long one run of the tool may take: a conversion of a fixture is
// milliseconds; this bounds a hung child.
const TOOL_TIMEOUT_MS = 30_000

let bun = which("bun")
let pkg = await packageDir("@solidrt/2d")
let sandbox = await realpath(".")
let tool = join(pkg, "tools", "atlas.ts")
let fixture = (name: string) => join(pkg, "tests", "fixtures", "atlas", name)
let expected = await file(fixture("hero.frames.json")).text()

async function runTool(args: string[], cwd = sandbox): Promise<Run> {
  if (bun === null) throw new Error("bun is not on the PATH")
  return runCommand(bun, [tool, ...args], cwd, TOOL_TIMEOUT_MS)
}

// The sandbox paths a test writes, removed at its end on every outcome.
async function withFiles(names: string[], body: (paths: string[]) => Promise<void>): Promise<void> {
  let paths = names.map((name) => join(sandbox, name))
  try {
    await body(paths)
  } finally {
    for (let path of paths) await file(path).remove()
  }
}

test("the four fixture maps of one sheet convert to the fixture table", async () => {
  await withFiles(
    ["hash.frames.json", "array.frames.json", "phaser3.frames.json", "xml.frames.json"],
    async ([hash, array, phaser3, xml]) => {
      for (let [map, out] of [
        ["hero.json", hash!],
        ["hero-array.json", array!],
        ["hero-phaser3.json", phaser3!],
        ["hero.xml", xml!],
      ] as const) {
        let run = await runTool([fixture(map), "-o", out])
        expect(run.stderr).toBe("")
        expect(run.code).toBe(0)
        expect(await file(out).text()).toBe(expected)
        expect(run.stdout.startsWith(`${out}: 3 frames, 2 trimmed, 3 with an anchor\n`)).toBe(true)
      }
    },
  )
})

test("the default output is the map's name with .frames.json in the current folder, and the report names what it dropped", async () => {
  await withFiles(["hero.frames.json"], async ([out]) => {
    let run = await runTool([fixture("hero.json")])
    expect(run.code).toBe(0)
    expect(await file(out!).text()).toBe(expected)
    expect(run.stdout).toBe(
      "hero.frames.json: 3 frames, 2 trimmed, 3 with an anchor\n  Not in the record: 1 animation\n",
    )
  })
})

test("--help prints the usage, and a wrong argument prints the error and the usage", async () => {
  let help = await runTool(["--help"])
  expect(help.code).toBe(0)
  expect(help.stdout.startsWith("Usage: sol tool 2d/atlas <map>")).toBe(true)
  let unknown = await runTool([fixture("hero.xml"), "--rotate"])
  expect(unknown.code).toBe(1)
  expect(unknown.stderr).toBe("Unknown option --rotate\n")
  expect(unknown.stdout.startsWith("Usage:")).toBe(true)
  let missing = await runTool([fixture("hero.xml"), "-o"])
  expect(missing.code).toBe(1)
  expect(missing.stderr).toBe("Missing value for -o\n")
  // A byte count is decimal digits, as a map's numbers are decimals:
  // Number() alone would read the hex, the exponent and the spacing.
  for (let value of [
    "0",
    "-1",
    "+16",
    "1.5",
    "0x10",
    "1e3",
    " 1e3 ",
    " 16",
    "16 ",
    "",
    "Infinity",
  ]) {
    let bound = await runTool([fixture("hero.xml"), "--max-bytes", value])
    expect(bound.code).toBe(1)
    expect(bound.stderr).toBe(
      `--max-bytes takes a positive whole number in decimal digits, not ${JSON.stringify(value)}\n`,
    )
  }
})

// A map of an Adobe Animate run: a pivot on the first frame only.
const ANIMATE_RUN = `<TextureAtlas imagePath="run.png">
  <SubTexture name="run0001" x="0" y="0" width="4" height="4" pivotX="2" pivotY="4"/>
  <SubTexture name="run0002" x="4" y="0" width="4" height="4"/>
</TextureAtlas>
`

test("--spread-pivots copies a run's pivot, and without it the report hints at it", async () => {
  await withFiles(["run.xml", "run.frames.json"], async ([map, out]) => {
    await file(map!).write(ANIMATE_RUN)
    let without = await runTool([map!])
    expect(without.code).toBe(0)
    expect(without.stdout).toBe(
      "run.frames.json: 2 frames, 0 trimmed, 1 with an anchor\n" +
        "  1 frame of a numbered run state no pivot where the run's first frame does (an Adobe Animate export); --spread-pivots copies it\n",
    )
    let spread = await runTool([map!, "--spread-pivots"])
    expect(spread.stdout).toBe("run.frames.json: 2 frames, 0 trimmed, 2 with an anchor\n")
    expect(JSON.parse(await file(out!).text())).toEqual({
      run0001: { x: 0, y: 0, w: 4, h: 4, anchorX: 0.5, anchorY: 1 },
      run0002: { x: 4, y: 0, w: 4, h: 4, anchorX: 0.5, anchorY: 1 },
    })
  })
})

test("--spread-pivots on a JSON map says that it changed nothing", async () => {
  await withFiles(["out.frames.json"], async ([out]) => {
    let run = await runTool([fixture("hero-array.json"), "-o", out!, "--spread-pivots"])
    expect(run.code).toBe(0)
    expect(run.stdout).toBe(
      `${out}: 3 frames, 2 trimmed, 3 with an anchor\n  Not applied: --spread-pivots is for Starling XML maps only\n`,
    )
    expect(await file(out!).text()).toBe(expected)
  })
})

// A Starling map of one frame named `name`, after `declaration`.
let oneFrameXml = (declaration: string, name: string) =>
  `${declaration}<TextureAtlas imagePath="a.png"><SubTexture name="${name}" x="0" y="0" width="4" height="4"/></TextureAtlas>\n`

// `text` as UTF-16 bytes, little or big endian, with or without the byte
// order mark.
function utf16(text: string, littleEndian: boolean, mark: boolean): Uint8Array {
  let units = (mark ? "\ufeff" : "") + text
  let bytes = new Uint8Array(units.length * 2)
  let view = new DataView(bytes.buffer)
  for (let i = 0; i < units.length; i++) view.setUint16(i * 2, units.charCodeAt(i), littleEndian)
  return bytes
}

// `text`, every character below U+0100, as ISO-8859-1 bytes.
let latin1 = (text: string) => Uint8Array.from(text, (c) => c.charCodeAt(0))

// A name with a character outside ASCII, to see each decoding.
const ACCENTED = "caf\u00e9"

test("an XML map is read in the encoding its mark or its declaration names", async () => {
  await withFiles(["encoded.xml", "out.frames.json"], async ([map, out]) => {
    let cases: [string, Uint8Array][] = [
      [
        "UTF-16LE with a mark",
        utf16(oneFrameXml(`<?xml version="1.0" encoding="UTF-16"?>`, ACCENTED), true, true),
      ],
      [
        "UTF-16BE with a mark",
        utf16(oneFrameXml(`<?xml version="1.0" encoding="UTF-16"?>`, ACCENTED), false, true),
      ],
      [
        "UTF-16LE without a mark",
        utf16(oneFrameXml(`<?xml version="1.0" encoding="UTF-16"?>`, ACCENTED), true, false),
      ],
      [
        "UTF-8 with a mark",
        new Uint8Array([
          0xef,
          0xbb,
          0xbf,
          ...new TextEncoder().encode(oneFrameXml(`<?xml version="1.0"?>`, ACCENTED)),
        ]),
      ],
      ["ISO-8859-1", latin1(oneFrameXml(`<?xml version="1.0" encoding="ISO-8859-1"?>`, ACCENTED))],
      [
        "iso-8859-1 in single quotes",
        latin1(oneFrameXml(`<?xml version='1.0' encoding='iso-8859-1'?>`, ACCENTED)),
      ],
    ]
    for (let [what, bytes] of cases) {
      await file(map!).write(bytes)
      let run = await runTool([map!, "-o", out!])
      expect(`${what}: ${run.stderr}`).toBe(`${what}: `)
      expect(run.code).toBe(0)
      expect(Object.keys(JSON.parse(await file(out!).text()))).toEqual([ACCENTED])
      await file(out!).remove()
    }
  })
})

test("a declared encoding the bytes do not have, or that the tool does not read, ends in exit 1", async () => {
  await withFiles(["encoded.xml", "out.frames.json"], async ([map, out]) => {
    let cases: [Uint8Array, string][] = [
      // The check and the parser read one text: the DOCTYPE of a UTF-16 map
      // without a mark is found, and its entity is never expanded.
      [
        utf16(
          `<?xml version="1.0" encoding="UTF-16"?><!DOCTYPE TextureAtlas [<!ENTITY n "a">]><TextureAtlas><SubTexture name="&n;" x="0" y="0" width="4" height="4"/></TextureAtlas>`,
          true,
          false,
        ),
        "The map has a DOCTYPE, which an atlas map never carries",
      ],
      [
        new TextEncoder().encode(oneFrameXml(`<?xml version="1.0" encoding="UTF-16"?>`, "a")),
        `The map declares the encoding "UTF-16" but is not UTF-16`,
      ],
      [
        utf16(oneFrameXml(`<?xml version="1.0" encoding="ISO-8859-1"?>`, "a"), true, true),
        `The map is UTF-16 by its first bytes but declares the encoding "ISO-8859-1"`,
      ],
      [
        new TextEncoder().encode(oneFrameXml(`<?xml version="1.0" encoding="Shift_JIS"?>`, "a")),
        `The map declares the encoding "Shift_JIS"; the tool reads UTF-8, UTF-16 and ISO-8859-1`,
      ],
      [
        new TextEncoder().encode(`<?xml version="1.0"${" ".repeat(300)}?><TextureAtlas/>`),
        "The XML declaration does not end within its first 256 characters",
      ],
      // Names an object would answer from its prototype.
      ...["constructor", "__proto__", "toString", "hasOwnProperty"].map(
        (name): [Uint8Array, string] => [
          new TextEncoder().encode(oneFrameXml(`<?xml version="1.0" encoding="${name}"?>`, "a")),
          `The map declares the encoding "${name}"; the tool reads UTF-8, UTF-16 and ISO-8859-1`,
        ],
      ),
    ]
    for (let [bytes, message] of cases) {
      await file(map!).write(bytes)
      let run = await runTool([map!, "-o", out!])
      expect(run.stderr).toBe(`${map}: ${message}\n`)
      expect(run.code).toBe(1)
      expect(await file(out!).exists()).toBe(false)
    }
  })
})

test("bytes that are not valid in the map's encoding end in exit 1, not in a U+FFFD", async () => {
  await withFiles(["bytes.xml", "out.frames.json"], async ([map, out]) => {
    let cases: [Uint8Array, string][] = [
      // A Latin-1 byte (0xE9) in a map without a declaration, which is UTF-8.
      [latin1(oneFrameXml("", ACCENTED)), "The map is not valid UTF-8"],
      // The same in a JSON map.
      [
        latin1(`{"frames": {"${ACCENTED}": {"frame": {"x":0,"y":0,"w":4,"h":4}}}}`),
        "The map is not valid UTF-8",
      ],
      // A UTF-8 map with a mark and a stray continuation byte.
      [
        new Uint8Array([0xef, 0xbb, 0xbf, ...latin1(oneFrameXml("", "a")), 0x80]),
        "The map is not valid UTF-8",
      ],
      // A UTF-16 map with an unpaired surrogate in a name.
      [
        utf16(oneFrameXml(`<?xml version="1.0" encoding="UTF-16"?>`, "a\ud800"), true, true),
        "The map is not valid UTF-16",
      ],
    ]
    for (let [bytes, message] of cases) {
      await file(map!).write(bytes)
      let run = await runTool([map!, "-o", out!])
      expect(run.stderr).toBe(`${map}: ${message}\n`)
      expect(run.code).toBe(1)
      expect(await file(out!).exists()).toBe(false)
    }
  })
})

// How long the tool may take on a crafted map: two thirds of the run's
// own timeout. A one-sided bound, set far from both sides: a linear
// conversion of these takes up to a quarter of a second plus the spawn
// (release bun, a desktop), so a slow runner (a spawn, a virus scan, the
// 7 MB write) has a wide margin; a pattern that backtracks over a long
// value takes minutes to hours. A pivot spread that pairs every frame with
// every frame takes half a minute to a minute here, near the bound on a
// fast machine: its linear time is bounded in the module test too
// (atlas-map.test.ts), where the quadratic form takes about five minutes.
// A ratio of two sizes was rejected: a load spike in either run flips it.
const CRAFTED_MAP_MS = (TOOL_TIMEOUT_MS * 2) / 3

// The length of a crafted value: a map of about 400 KB.
const CRAFTED = 400_000

// The frames of the crafted spread map, half of them pivoted runs that
// start no other name: about 7 MB, under the default --max-bytes.
const CRAFTED_FRAMES = 100_000

test("a crafted map converts or fails within a bound", async () => {
  await withFiles(["crafted.xml", "out.frames.json"], async ([map, out]) => {
    let digits = "1".repeat(CRAFTED)
    let frames: string[] = []
    for (let i = 0; i < CRAFTED_FRAMES; i++) {
      frames.push(
        i % 2 === 0
          ? `<SubTexture name="p${i}_1" x="0" y="0" width="4" height="4" pivotX="1" pivotY="1"/>`
          : `<SubTexture name="q${i}" x="0" y="0" width="4" height="4"/>`,
      )
    }
    let cases: [string, string, number][] = [
      [
        "a number of digits that ends in a letter",
        `<TextureAtlas><SubTexture name="a" x="${digits}x" y="0" width="4" height="4"/></TextureAtlas>`,
        1,
      ],
      [
        "a pivoted name that nearly ends in a run number",
        `<TextureAtlas><SubTexture name="a${digits}x" x="0" y="0" width="4" height="4" pivotX="1" pivotY="1"/></TextureAtlas>`,
        0,
      ],
      ["many pivoted runs", `<TextureAtlas>${frames.join("")}</TextureAtlas>`, 0],
    ]
    for (let [what, content, code] of cases) {
      await file(map!).write(content)
      let start = performance.now()
      let run = await runTool([map!, "-o", out!])
      let spent = performance.now() - start
      expect(`${what}: exit ${run.code}, in time ${spent < CRAFTED_MAP_MS}`).toBe(
        `${what}: exit ${code}, in time true`,
      )
      await file(out!).remove()
    }
  })
})

// The length of an outside name no message quotes in full.
const LONG = 200_000

test("a parser's message and a root element name are quoted cut", async () => {
  await withFiles(["long.xml", "out.frames.json"], async ([map, out]) => {
    let long = "n".repeat(LONG)
    for (let content of [
      `<TextureAtlas><${long}></TextureAtlas>`,
      `<${long}/>`,
      `{"frames": ${long}}`,
    ]) {
      await file(map!).write(content)
      let run = await runTool([map!, "-o", out!])
      expect(run.code).toBe(1)
      expect(run.stderr.startsWith(`${map}: `)).toBe(true)
      expect(run.stderr.length < map!.length + 400).toBe(true)
      expect(run.stderr.includes("nnn...")).toBe(true)
    }
  })
})

// How deep the crafted JSON value nests: deeper than the stack
// JSON.stringify and String recurse on.
const DEEP = 100_000

// Bad maps, each with the start of the message the tool prints after the
// file's name.
const BAD_MAPS: [string, string, string][] = [
  [
    "rotated.xml",
    `<TextureAtlas><SubTexture name="arm_upper" x="0" y="0" width="4" height="4" rotated="true"/></TextureAtlas>`,
    "Frame 'arm_upper' is rotated. Export the sheet without rotation",
  ],
  [
    "unclosed.xml",
    `<TextureAtlas><SubTexture name="a" x="0" y="0" width="4" height="4"></TextureAtlas>`,
    "XML Parse error",
  ],
  [
    "doctype.xml",
    `<!DOCTYPE TextureAtlas [<!ENTITY n "a">]><TextureAtlas><SubTexture name="&n;" x="0" y="0" width="4" height="4"/></TextureAtlas>`,
    "The map has a DOCTYPE",
  ],
  [
    "other.xml",
    `<svg width="4" height="4"/>`,
    "Not an atlas map: the root element is <svg>, not <TextureAtlas>",
  ],
  ["broken.json", `{"frames": {"a": {"frame": {"x":0,"y":0,"w":4,"h":4}}`, "JSON Parse error"],
  [
    "multi.json",
    `{"textures": [{"image": "a.png", "frames": []}, {"image": "b.png", "frames": []}]}`,
    "The map lists 2 sheets (a multipack). Convert one map per sheet",
  ],
  ["empty.xml", `<TextureAtlas imagePath="a.png"></TextureAtlas>`, "The map has no frames"],
  // Every element in the root is a frame, spelled so; any other, beside
  // frames or alone, is an error, not a frame the table drops.
  [
    "nested.xml",
    `<TextureAtlas><group><SubTexture name="a" x="0" y="0" width="4" height="4"/></group><subtexture name="b" x="0" y="0" width="4" height="4"/></TextureAtlas>`,
    "The map has 2 elements that are not frames, the first <group> inside <TextureAtlas>: a frame is a <SubTexture> element directly inside <TextureAtlas>, spelled so, with no element inside it",
  ],
  [
    "stray.xml",
    `<TextureAtlas><SubTexture name="a" x="0" y="0" width="4" height="4"/><SUBTEXTURE name="b" x="4" y="0" width="4" height="4"/></TextureAtlas>`,
    "The map has 1 element that is not a frame, the first <SUBTEXTURE> inside <TextureAtlas>:",
  ],
  [
    "prefixed.xml",
    `<TextureAtlas xmlns:x="urn:x"><SubTexture name="a" x="0" y="0" width="4" height="4"/><x:SubTexture name="b" x="4" y="0" width="4" height="4"/></TextureAtlas>`,
    "The map has 1 element that is not a frame, the first <x:SubTexture> inside <TextureAtlas>:",
  ],
  [
    "sprite.xml",
    `<TextureAtlas><SubTexture name="a" x="0" y="0" width="4" height="4"/><sprite n="b" x="4" y="0" w="4" h="4"/></TextureAtlas>`,
    "The map has 1 element that is not a frame, the first <sprite> inside <TextureAtlas>:",
  ],
  [
    "inner.xml",
    `<TextureAtlas><SubTexture name="a" x="0" y="0" width="4" height="4"><SubTexture name="b" x="4" y="0" width="4" height="4"/></SubTexture></TextureAtlas>`,
    "The map has 1 element that is not a frame, the first <SubTexture> inside <SubTexture>:",
  ],
  // Text other than spacing, in the root or in a frame (a CDATA section is
  // text).
  [
    "text.xml",
    `<TextureAtlas>frames<SubTexture name="a" x="0" y="0" width="4" height="4"/></TextureAtlas>`,
    `The map has the text "frames" inside <TextureAtlas>, where a Starling map holds none`,
  ],
  [
    "inner-text.xml",
    `<TextureAtlas><SubTexture name="a" x="0" y="0" width="4" height="4"><![CDATA[b]]></SubTexture></TextureAtlas>`,
    `The map has the text "b" inside <SubTexture>, where a Starling map holds none`,
  ],
  // A number past the largest double, a flag that is not true or false,
  // half a pair: errors, not Infinity in the table (written as null), not
  // "false", not 0.
  [
    "overflow.xml",
    `<TextureAtlas><SubTexture name="a" x="0" y="0" width="1e999" height="4"/></TextureAtlas>`,
    `Frame 'a': "width" is not a finite number: "1e999"`,
  ],
  [
    "overflow.json",
    `{"frames": {"a": {"frame": {"x": 0, "y": 0, "w": 4, "h": 1e999}}}}`,
    `Frame 'a': "frame" must be { x, y, w, h } of finite numbers; its "h" is Infinity`,
  ],
  [
    "quotient.xml",
    `<TextureAtlas><SubTexture name="a" x="0" y="0" width="1e-300" height="4" pivotX="1e300" pivotY="0"/></TextureAtlas>`,
    "Frame 'a': the pivot (1e+300, 0) over the 1e-300 x 4 source box is not a finite fraction",
  ],
  [
    "flag.xml",
    `<TextureAtlas><SubTexture name="a" x="0" y="0" width="4" height="4" rotated="1"/></TextureAtlas>`,
    `Frame 'a': "rotated" must be true or false, got "1"`,
  ],
  [
    "half.xml",
    `<TextureAtlas><SubTexture name="a" x="0" y="0" width="4" height="4" frameX="-1" frameWidth="8" frameHeight="8"/></TextureAtlas>`,
    `Frame 'a' states "frameX" without "frameY"`,
  ],
  // A value too deep to quote is named by a fixed phrase, not a crash.
  [
    "deep.json",
    `{"frames": {"a": {"frame": ${"[".repeat(DEEP)}${"]".repeat(DEEP)}}}}`,
    `Frame 'a': "frame" must be { x, y, w, h } of finite numbers, got (a value that cannot be quoted)`,
  ],
  ["empty.json", `{"frames": {}, "meta": {"size": {"w": 4, "h": 4}}}`, "The map has no frames"],
  ["package.json", `{"name": "an-app"}`, `Not an atlas map: no "frames" object or list`],
  ["plain.txt", `frames: 3`, "Not an atlas map: a TexturePacker or DragonBones JSON map starts with {"],
]

for (let [name, content, message] of BAD_MAPS) {
  test(`a bad map ends in exit 1 with the file named and no output: ${name}`, async () => {
    await withFiles([name, "out.frames.json"], async ([map, out]) => {
      await file(map!).write(content)
      let run = await runTool([map!, "-o", out!])
      expect(run.code).toBe(1)
      expect(run.stderr.startsWith(`${map}: ${message}`)).toBe(true)
      expect(run.stdout).toBe("")
      expect(await file(out!).exists()).toBe(false)
    })
  })
}

test("a map over --max-bytes, or a missing map, ends in exit 1 with the file named and no output", async () => {
  await withFiles(["out.frames.json"], async ([out]) => {
    let size = (await file(fixture("hero.xml")).stat()).size
    let over = await runTool([fixture("hero.xml"), "-o", out!, "--max-bytes", String(size - 1)])
    expect(over.code).toBe(1)
    expect(over.stderr).toBe(
      `${fixture("hero.xml")}: The map is ${size} bytes, over the limit of ${size - 1} (--max-bytes)\n`,
    )
    expect(await file(out!).exists()).toBe(false)
    // At the limit it converts.
    expect(
      (await runTool([fixture("hero.xml"), "-o", out!, "--max-bytes", String(size)])).code,
    ).toBe(0)
    await file(out!).remove()
    let gone = join(sandbox, "gone.xml")
    let missing = await runTool([gone, "-o", out!])
    expect(missing.code).toBe(1)
    expect(missing.stderr).toBe(`${gone}: The map does not exist\n`)
    expect(await file(out!).exists()).toBe(false)
    // A folder is not a map.
    let folder = join(pkg, "tests", "fixtures", "atlas")
    let notFile = await runTool([folder, "-o", out!])
    expect(notFile.code).toBe(1)
    expect(notFile.stderr).toBe(`${folder}: The map is not a regular file\n`)
    expect(await file(out!).exists()).toBe(false)
  })
})

// bun's module path comment in a bundle (`// src/atlas-map.ts`, from the
// package folder): it is there whenever any code of the module is, even
// one function a tree shake keeps.
let holds = (code: string, module: string) =>
  new RegExp(`^// src[/\\\\]${module.replace(".", "\\.")}$`, "m").test(code)

test("no runtime entry of the package bundles the mapping module", async () => {
  if (bun === null) throw new Error("bun is not on the PATH")
  // Bundle an entry with every package import left outside, so the bundle
  // holds exactly the package's own files the entry reaches.
  let bundle = async (entry: string) => {
    let out = await command(bun!, ["build", entry, "--packages", "external", "--target", "bun"], {
      cwd: pkg,
      timeoutMs: TOOL_TIMEOUT_MS,
    }).output()
    expect(out.code).toBe(0)
    return String(out.stdout)
  }
  // The check can fail: an entry that imports one function of the mapping
  // module holds both build-time modules.
  await withFiles(["control.ts"], async ([control]) => {
    await file(control!).write(
      `import { starlingFrames } from ${JSON.stringify(join(pkg, "src", "atlas-map.ts"))}\nconsole.log(starlingFrames)\n`,
    )
    let code = await bundle(control!)
    expect(holds(code, "atlas-map.ts")).toBe(true)
    expect(holds(code, "map-text.ts")).toBe(true)
  })
  let manifest = await file(join(pkg, "package.json")).json()
  // The build-time entries: the map mapping and the skeleton readers.
  let runtime = Object.entries(manifest.exports as Record<string, string>).filter(
    ([name]) => name !== "./atlas-map" && name !== "./skeleton-source",
  )
  expect(runtime.map(([name]) => name).sort()).toEqual([".", "./glsl"])
  for (let [, path] of runtime) {
    let code = await bundle(join(pkg, path))
    // The control: the entry's own module is named in its bundle.
    expect(holds(code, path.replace("./src/", ""))).toBe(true)
    expect(holds(code, "atlas-map.ts")).toBe(false)
    expect(holds(code, "map-text.ts")).toBe(false)
    expect(holds(code, "skeleton-source.ts")).toBe(false)
    expect(holds(code, "atlas-map-read.ts")).toBe(false)
    // A self-import would stay outside the bundle: there is none.
    expect(code.includes(`"@solidrt/2d`)).toBe(false)
  }
})

test("atlas.tool.json declares the converting form with no default sources", async () => {
  let declaration = toolDeclaration(await file(join(pkg, "tools", "atlas.tool.json")).json())
  expect(declaration).toEqual({ convert: CONVERT_VERSION, writes: "frames" })
  expect(declaration.sources).toBe(undefined)
})

// A request as the caller writes it, for a source below `project`, with
// every file the tool writes in the sandbox.
let request = (project: string, source: string, options: Record<string, unknown>) => ({
  version: CONVERT_VERSION,
  project,
  source,
  output: join(sandbox, "output"),
  result: join(sandbox, "result.json"),
  options,
  cache: sandbox,
  profile: "dev",
})

test("--convert writes the table and a result with three empty lists", async () => {
  await withFiles(
    ["request.json", "output", "result.json"],
    async ([requestFile, output, result]) => {
      await file(requestFile!).write(
        JSON.stringify(request(pkg, "tests/fixtures/atlas/hero.xml", {})),
      )
      let run = await runTool(["--convert", requestFile!], pkg)
      expect(run.stderr).toBe("")
      expect(run.code).toBe(0)
      expect(await file(output!).text()).toBe(expected)
      let written = await file(result!).json()
      expect(written).toEqual({ inputs: [], consumed: [], cache: [] })
      expect(convertResult(written)).toEqual(written)
      // The report goes to stdout, as progress, without the source's path:
      // the asset stage puts it in front of each line.
      expect(run.stdout).toBe("3 frames, 2 trimmed, 3 with an anchor\n")
    },
  )
})

test("--convert applies spreadPivots and maxBytes, and rejects a wrong option in one sentence", async () => {
  await withFiles(
    ["run.xml", "request.json", "output", "result.json"],
    async ([map, requestFile, output, result]) => {
      await file(map!).write(ANIMATE_RUN)
      let convert = async (options: Record<string, unknown>) => {
        await file(requestFile!).write(JSON.stringify(request(sandbox, "run.xml", options)))
        return runTool(["--convert", requestFile!])
      }
      let plain = await convert({})
      expect(plain.code).toBe(0)
      expect(plain.stdout.includes(`the option "spreadPivots" copies it`)).toBe(true)
      expect(JSON.parse(await file(output!).text()).run0002).toEqual({ x: 4, y: 0, w: 4, h: 4 })
      let spread = await convert({ spreadPivots: true })
      expect(spread.code).toBe(0)
      expect(JSON.parse(await file(output!).text()).run0002).toEqual({
        x: 4,
        y: 0,
        w: 4,
        h: 4,
        anchorX: 0.5,
        anchorY: 1,
      })
      await file(output!).remove()
      await file(result!).remove()
      let unknown = await convert({ spreadPivot: true })
      expect(unknown.code).toBe(1)
      expect(unknown.stderr).toBe(
        `Unknown option "spreadPivot" (expected spreadPivots, maxBytes)\n`,
      )
      let wrongType = await convert({ spreadPivots: "yes" })
      expect(wrongType.code).toBe(1)
      expect(wrongType.stderr).toBe(
        `Option "spreadPivots" must be true or false, not "yes"\n`,
      )
      // An option's value is quoted cut.
      let long = await convert({ spreadPivots: "y".repeat(LONG) })
      expect(long.code).toBe(1)
      expect(long.stderr.includes(`must be true or false, not "yyy`)).toBe(true)
      expect(long.stderr.includes("yyy...")).toBe(true)
      expect(long.stderr.length < 400).toBe(true)
      let small = await convert({ maxBytes: 10 })
      expect(small.code).toBe(1)
      let mapBytes = new TextEncoder().encode(ANIMATE_RUN).length
      expect(small.stderr).toBe(`The map is ${mapBytes} bytes, over the limit of 10 (maxBytes)\n`)
      // A missing source is one sentence, as in every tool.
      await file(requestFile!).write(JSON.stringify(request(sandbox, "gone.xml", {})))
      let gone = await runTool(["--convert", requestFile!])
      expect(gone.code).toBe(1)
      expect(gone.stderr).toBe("The map does not exist\n")
      for (let [bound, shown] of [
        [1.5, "1.5"],
        [0, "0"],
        [-16, "-16"],
        ["16", `"16"`],
        [true, "true"],
      ] as [unknown, string][]) {
        let badBound = await convert({ maxBytes: bound })
        expect(badBound.code).toBe(1)
        expect(badBound.stderr).toBe(
          `Option "maxBytes" must be a positive integer, not ${shown}\n`,
        )
      }
      // No failure wrote an output or a result.
      expect(await file(output!).exists()).toBe(false)
      expect(await file(result!).exists()).toBe(false)
    },
  )
})

test("--convert with a request that is not one names the request file", async () => {
  await withFiles(["request.json"], async ([requestFile]) => {
    await file(requestFile!).write(JSON.stringify({ version: CONVERT_VERSION }))
    let run = await runTool(["--convert", requestFile!])
    expect(run.code).toBe(1)
    expect(run.stderr.startsWith(`${requestFile}: Convert request: `)).toBe(true)
  })
})

test("the report names the frame and sheet attributes the reader does not know", async () => {
  await withFiles(["named.xml", "out.frames.json"], async ([map, out]) => {
    await file(map!).write(
      `<TextureAtlas imagePath="a.png" width="16" height="8"><SubTexture name="a" x="0" y="0" width="4" height="4" duration="100"/></TextureAtlas>`,
    )
    let run = await runTool([map!, "-o", out!])
    expect(run.stderr).toBe("")
    expect(run.code).toBe(0)
    expect(run.stdout).toBe(
      `${out}: 1 frame, 0 trimmed, 0 with an anchor\n  Not in the record: 1 frame attribute ("duration"), 2 sheet attributes ("width", "height")\n`,
    )
  })
})

// Every character a message must not print raw.
const RAW_CONTROL = /[\u0000-\u001f\u007f-\u009f\u2028\u2029]/

test("a name with control characters prints on one line of stderr", async () => {
  await withFiles(["control.json", "control.xml", "out.frames.json"], async ([json, xml, out]) => {
    await file(json!).write(
      JSON.stringify({
        frames: {
          "a\u001b[31m\u0007\nforged\u2028": { frame: { x: 0, y: 0, w: 4, h: 4 }, rotated: true },
        },
      }),
    )
    await file(xml!).write(
      `<TextureAtlas><SubTexture name="a&#10;forged&#13;" x="0" y="0" width="4" height="4" rotated="true"/></TextureAtlas>`,
    )
    for (let [map, shown] of [
      [json!, "a\\u001b[31m\\u0007\\nforged\\u2028"],
      [xml!, "a\\nforged\\r"],
    ] as const) {
      let run = await runTool([map, "-o", out!])
      expect(run.code).toBe(1)
      expect(run.stderr).toBe(
        `${map}: Frame '${shown}' is rotated. Export the sheet without rotation\n`,
      )
      expect(RAW_CONTROL.test(run.stderr.slice(0, -1))).toBe(false)
    }
  })
})

test("spacing around a value is XML's four characters only", async () => {
  await withFiles(["space.xml", "out.frames.json"], async ([map, out]) => {
    for (let [x, rotated, code] of [
      ["&#9;1&#10;", " false ", 0],
      ["&#xA0;1", "false", 1],
      ["&#x3000;1", "false", 1],
      ["1&#x2028;", "false", 1],
      ["1", "&#xA0;true", 1],
    ] as const) {
      await file(map!).write(
        `<TextureAtlas><SubTexture name="a" x="${x}" y="0" width="4" height="4" rotated="${rotated}"/></TextureAtlas>`,
      )
      let run = await runTool([map!, "-o", out!])
      expect(run.code).toBe(code)
      if (code === 1) expect(run.stderr.startsWith(`${map}: Frame 'a': "`)).toBe(true)
      await file(out!).remove()
    }
  })
})

test("a DragonBones texture map converts through the one map reader", async () => {
  await withFiles(["rig.frames.json"], async ([out]) => {
    let run = await runTool([join(pkg, "tests", "fixtures", "skeleton", "rig_tex.json"), "-o", out!])
    expect(run.stderr).toBe("")
    expect(run.code).toBe(0)
    expect(await file(out!).json()).toEqual({
      torso: { x: 0, y: 0, w: 8, h: 8 },
      hand: { x: 8, y: 0, w: 4, h: 4, trim: { x: 1, y: 1, w: 6, h: 6 } },
      limb: { x: 12, y: 0, w: 4, h: 16 },
    })
    expect(run.stdout).toBe(`${out}: 3 frames, 1 trimmed, 0 with an anchor\n`)
  })
})
