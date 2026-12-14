// Text keeps drawing while its size changes every frame. Above the size
// the text atlas makes cells at, every size draws the cap's cells,
// stretched, so the growth adds no cells: this case covers the stretching.
// Below it every size is a style of its own, warmed on first sight, so the
// atlas fills to its side cap within a few steps and every later style
// takes its room by eviction (no cell is old enough for the age rule in a
// run this short): that case covers eviction at the cap. The rules of the
// eviction are pinned by alloy's unit tests (tests/glyphs.rs).

import { test, expect } from "@solidrt/test"
import { createSignal } from "@solidrt/core"

// The display scale both cases run at: a logical size is twice as many
// device pixels per em.
const DISPLAY_SCALE = 2
// Above the cap (256 device px per em): the growth, logical px, one frame
// a step.
const LARGE_FIRST = 400
const LARGE_LAST = 460
// Below the cap: every step a device size, and so a style, of its own,
// and every few steps a capture of what the frame drew.
const BELOW_FIRST = 64
const BELOW_LAST = 127
const BELOW_STEP = 3
const CAPTURE_EVERY = 4
// The text atlas's side cap (lattice's TEXT_ATLAS_MAX_SIDE): the atlas is
// at it once the stepping is done, so the later styles were made room for.
const ATLAS_CAP = 4096
// Many distinct glyphs, so a style's own cells take a good share of the
// atlas and the cap is reached with or without the warm-ups.
const ALPHABET = "AaBbCcDdEeFfGgHhIiJjKkLlMmNnOoPpQqRrSsTtUuVvWwXxYyZz"

function inked(pixels: { width: number; height: number; data: Uint8Array }): number {
  let count = 0
  for (let i = 3; i < pixels.data.length; i += 4) if (pixels.data[i]! > 0) count++
  return count
}

test(
  "a text above the atlas's cell size draws stretched cells while its size changes every frame",
  async app => {
    let [size, setSize] = createSignal(LARGE_FIRST)
    let block = await app.mount(() => (
      <text fontSize={size()} color="#ffffff">
        Hello
      </text>
    ))
    expect(inked(await app.painted(block))).toBeGreaterThan(0)
    for (let next = LARGE_FIRST + 1; next < LARGE_LAST; next++) {
      setSize(next)
      await app.frame()
    }
    setSize(LARGE_LAST)
    expect(inked(await app.painted(block))).toBeGreaterThan(0)
  },
  { scale: DISPLAY_SCALE },
)

test(
  "a text stepping through sizes below the atlas's cell size draws at every step",
  async app => {
    let [size, setSize] = createSignal(BELOW_FIRST)
    let block = await app.mount(() => (
      <text fontSize={size()} color="#ffffff">
        {ALPHABET}
      </text>
    ))
    let step = 0
    for (let next = BELOW_FIRST; next <= BELOW_LAST; next += BELOW_STEP) {
      setSize(next)
      if (step++ % CAPTURE_EVERY === 0) expect(inked(await app.painted(block))).toBeGreaterThan(0)
      else await app.frame()
    }
    expect(inked(await app.painted(block))).toBeGreaterThan(0)
    let stats = app.stats({ windowFrames: 1 })
    expect([stats.textAtlasWidth, stats.textAtlasHeight]).toEqual([ATLAS_CAP, ATLAS_CAP])
  },
  { scale: DISPLAY_SCALE },
)
