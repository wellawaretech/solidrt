// createScroll under random mixes of everything that moves its offset:
// shifts, scrolls, flushes, frames and content that changes size, from
// outside a frame and from a post-layout handler behind the primitive's own.
// After every frame the view heads for the offset, and at rest the painted
// offset, the destination and the offset are one number in the range. The
// seeds are fixed, so a failure names a sequence that runs again.

import { test, expect } from "@solidrt/test"
import { createScroll, createSignal, flush, getScrollOffset, onLayout } from "@solidrt/core"
import type { Scroll } from "@solidrt/core"
import { shiftScroll } from "flux:rendertree"

const VIEWPORT = 100
const CONTENT = 3000
const SEQUENCES = 60
// Smaller than most scrolls, so that many of them end in a clamp.
const CONTENT_MIN = 150
const CONTENT_SPREAD = 1500
const SETTLE_MS = 20000

type Node = { id: number }

/** Lehmer's generator: the same numbers for the same seed, in [0, 1). */
function random(seed: number): () => number {
  const MODULUS = 2147483647
  const MULTIPLIER = 48271
  let state = seed
  return () => (state = (state * MULTIPLIER) % MODULUS) / MODULUS
}

for (let horizontal of [false, true]) {
  for (let [name, spec] of [
    ["a tween", { duration: 300, curve: "ease-out" }],
    ["a spring", { duration: 250 }],
  ] as const) {
    test(`the view and the offset agree after any mix, ${horizontal ? "horizontal" : "vertical"}, ${name}`, async (app) => {
      let axis: "x" | "y" = horizontal ? "x" : "y"
      let viewport: Node | undefined
      let content: Node | undefined
      let scroll!: Scroll
      let next: (() => void) | undefined
      let [length, setLength] = createSignal(CONTENT)
      await app.mount(() => {
        scroll = createScroll(
          () => viewport,
          () => content,
          { axis: horizontal ? "horizontal" : "vertical" },
        )
        onLayout(() => {
          let fn = next
          next = undefined
          fn?.()
        })
        let motion = () =>
          scroll.behavior() === "instant"
            ? undefined
            : { [horizontal ? "scrollX" : "scrollY"]: spec }
        return (
          <view
            ref={(n: Node) => (viewport = n)}
            width={VIEWPORT}
            height={VIEWPORT}
            overflow="hidden"
            flexDirection={horizontal ? "row" : "column"}
            transition={motion()}
            scrollX={scroll.offset().x}
            scrollY={scroll.offset().y}
          >
            <view
              ref={(n: Node) => (content = n)}
              width={horizontal ? length() : VIEWPORT}
              height={horizontal ? VIEWPORT : length()}
              flexShrink={0}
            />
          </view>
        )
      })
      await app.settle()
      let offset = () => scroll.offset()[axis]
      let heading = () => shiftScroll(viewport!.id, 0, 0)![axis]
      let painted = () => getScrollOffset(viewport!)![axis]

      for (let seed = 1; seed <= SEQUENCES; seed++) {
        let r = random(seed)
        let log: string[] = [`seed ${seed}`]
        let step = () => {
          let to = r() * 800 - 200
          let by = r() * 300 - 150
          let length = CONTENT_MIN + Math.floor(r() * CONTENT_SPREAD)
          let behavior = r() < 0.5 ? ("instant" as const) : ("auto" as const)
          let steps: [string, () => void][] = [
            [`shift ${by}`, () => scroll.shiftBy({ [axis]: by })],
            [
              `shift ${by} and back`,
              () => {
                let from = offset()
                scroll.shiftBy({ [axis]: by })
                scroll.scrollTo({ [axis]: from })
              },
            ],
            [`to ${to} ${behavior}`, () => scroll.scrollTo({ [axis]: to, behavior })],
            [`to the end ${behavior}`, () => scroll.scrollTo({ [axis]: Infinity, behavior })],
            [
              `to the destination ${behavior}`,
              () => scroll.scrollTo({ [axis]: heading(), behavior }),
            ],
            [`by ${by}`, () => scroll.scrollBy({ [axis]: by })],
            ["flush", () => flush()],
            [`content ${length}`, () => setLength(length)],
          ]
          let [label, run] = steps[Math.floor(r() * steps.length)]!
          log.push(label)
          run()
        }
        let batches = 2 + Math.floor(r() * 5)
        for (let batch = 0; batch < batches; batch++) {
          let count = 1 + Math.floor(r() * 3)
          let mix = () => {
            for (let i = 0; i < count; i++) step()
          }
          if (r() < 0.4) {
            log.push("in a round:")
            next = mix
            // Something to lay out, so that the handlers run.
            setLength((now) => now + 1)
          } else mix()
          let frames = 1 + Math.floor(r() * 4)
          for (let frame = 0; frame < frames; frame++) {
            await app.frame()
            log.push("frame")
            expect([log, heading()]).toEqual([log, offset()])
          }
        }
        await app.settle({ maxMs: SETTLE_MS })
        let range = scroll.range()[axis]
        expect([log, painted(), heading()]).toEqual([log, offset(), offset()])
        expect([log, offset() >= 0 && offset() <= range]).toEqual([log, true])
      }
    })
  }
}
