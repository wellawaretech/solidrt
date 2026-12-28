# Performance

SolidRT is an engine written in Rust, and JavaScript is its scripting
language, as Lua is in a game engine. This is different from Electron and
React Native. There, the app is JavaScript, and the engine serves it.

The engine runs your JavaScript in an interpreter (QuickJS), not in a JIT
compiler. Each prop write goes from JavaScript into the engine. Thus,
JavaScript that runs in each frame is the slow path. The work in the engine
and on the GPU is almost free.

Use JavaScript to coordinate: it sets targets and responds to input. Put
the work of each frame into the engine. This guide shows where each type of
work belongs.

## Let the runtime animate

Do not move elements with a JavaScript loop that writes values in each
frame. Declare the motion with the `transition` prop. The runtime then
calculates each frame in Rust. JavaScript runs only when a target changes,
for all the elements that move.

[Animation](/guides/animation/) shows how to use `transition`, and which
props are fast to animate.

## Move without a reflow: detached elements

A change to a layout prop starts a layout pass. The layout engine
calculates the boxes of the element and its neighbors again. The detached
elements (`<d-*>`) prevent this. A detached element has no layout box, so a
change to its `x`, `y`, `w` or `h` changes only that element.

Use detached elements for content that moves often, and for shapes that you
draw at coordinates, for example a chart. Use layout elements for the
structure of the screen.

## Keep content that does not change

`repaintBoundary` on a `<view>` keeps the drawing commands of its subtree. The
runtime uses them again until something in the subtree changes. With
`repaintBoundary="snapshot"`, the runtime also keeps the pixels. Use it for
heavy content that does not change, next to content that changes in each
frame.

The GPU has a maximum texture size (`limits.maxTextureSize`). A snapshot
that is larger than this limit keeps no pixels. The view then paints as if
it has no boundary. The runtime does not crop the content to the box. The
runtime does not apply the `shader` prop. `freeze` keeps no picture. The
render tree shows `snapshotInline: true` for the view.

## Long lists: mount only the rows on the screen

A `<For>` in a `<ScrollView>` makes the elements of all its rows. Each row
costs time and memory. For a list of less than a hundred rows, this is
satisfactory. With a thousand rows, the user sees the delay before the first
frame.

For a longer list, use
[`<VirtualList>`](/extensions/components/virtual-list/) from the components
extension. It takes the same data and the same row function as `<For>`. It
mounts only the rows in and near the viewport, thus the length of the data has
almost no effect on the cost. To make a list with your own scroll view, use
`createVirtualizer` from Core.

## Let the GPU draw

For a continuous effect, for example snow or an animated background, use a
fragment shader. The effect then costs one write in each frame (for
example, the time), however complex the effect is.

- `createShaderTexture` from `@solidrt/core/gpu` makes a texture from a
  shader. A `<texture>` shows it, and its `params` prop sets the uniforms.
- The `shader` prop of a `<view>` or of the `<window>` runs a shader over the
  pixels of the view or of the frame.

[Shaders](/core/shaders/) and [GPU](/core/gpu/) describe them.

## Many objects: the spatial core

Each element is a node in the render tree. Detached elements are
satisfactory up to some thousands of objects. For more objects, use the
[2D](/extensions/2d/) and [3D](/extensions/3d/) extensions.

These extensions keep their objects in the spatial core, a native transform
hierarchy in the runtime. A 2D layer draws thousands of sprites in one draw
call. The motion, the animation clips and the hit tests run in Rust.

## Heavy JavaScript: isolates

`flux:isolate` runs a module on its own thread. The work is not faster,
but the UI thread stays free, so the app continues to respond. Use it for
work that takes more than some milliseconds, for example to parse a large
file.

## Calculations: WebAssembly

`flux:wasm` runs WebAssembly modules. A C, C++ or Rust library that has a
WebAssembly build runs without changes, on all platforms.

There are two engines:

- An interpreter on all targets. On calculations, it is 4x to 88x faster
  than JavaScript.
- A compiler (the `wasm-native` feature) on most targets. On calculations,
  it is 18x to 960x faster than JavaScript.

## Fast cores or a long battery life

Many phones and tablets have fast and slow CPU cores. By default, SolidRT
keeps the threads that make the frames on the fast cores. Thus, a swipe and a
fling are smooth.

The cost is small. On a phone that was measured, an app at rest and a list that
scrolls use the same power in both modes. A light animation that runs on every
frame uses about 13% more CPU power, which is about 2% of the power of the
phone.

If your app shows a light animation for a long time, for example a clock, you
can save that part. Call `setPowerPreference("low-power")`. The operating system
then selects the cores, and a frame with much work can be late. To go back to
the default, call `setPowerPreference(null)`. You can change the mode while the
app runs.

## Garbage collection

The runtime must find and remove objects that the app no longer uses. This is
the garbage collection. JavaScript stops while it runs. The time increases with
the number of objects in the app. On a tablet that was measured, it was 51 ms to
62 ms for 65,000 objects.

By default, the runtime waits until the app is at rest: nothing moves, and no
finger is on the screen. Thus, a user does not see the stop. If the app is never
at rest, the runtime does the collection between two frames, each time that the
memory increased by 32 MB.

Most apps do not have to change this. A game that is never at rest can select
the time itself:

```ts
import { setGarbageCollection } from "@solidrt/core"
import { collectGarbage } from "flux:process"

setGarbageCollection({ atRest: false, headroom: Infinity })

function nextLevel() {
  collectGarbage()
}
```

`headroom` is the number of bytes that the memory can increase before the
runtime does a collection. A smaller number gives shorter stops, but more of
them. To go back to the default, call `setGarbageCollection(null)`.

## Your own engine code: Rust

Code that must run at full native speed belongs in Rust. A
[custom runtime](/guides/custom-runtime/) adds your own native module to the
engine. Your JavaScript imports the module and calls it directly. A native
module can also use a native library or a platform SDK.

## Measure

Measure before you change the code, and measure on the slowest device that
must run the app. A fast desktop computer does not show the problems of a
phone or a TV.

- `bun run dev --stats` shows an overlay with the frames per second, the
  memory, the garbage collections and the frame times. `bun run client --stats` does the same for
  a second window.
- A coding agent that uses [sol mcp](/tools/) can read the same statistics
  from the running app.
