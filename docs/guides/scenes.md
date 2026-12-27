# A first 2D or 3D scene

An app can show a 3D scene, or many moving pictures, next to its usual UI.
The GPU draws them, and you write them with JSX. This guide makes one scene
of each type.

If you make a UI with some animation, you do not need a scene. Read
[Animation](/guides/animation/) first.

## A 3D scene

<img src="/images/shelf.png" alt="Five colored books on a floor, with a shadow" width="900" height="640">

Make a project, and select `3d` in the picker. For a project that you have,
run `bun add @solidrt/3d`. Then replace the contents of `src/index.tsx`:

```tsx
import { createSignal, For, onFrame, render } from "@solidrt/core"
import {
  box,
  DirectionalLight,
  Group,
  HemisphereLight,
  Mesh,
  PerspectiveCamera,
  phong,
  plane,
  Scene,
} from "@solidrt/3d"

// The time of one turn of the shelf.
const TURN_MS = 20_000
// How far a book comes out of the row.
const PULL = 0.6
// From the middle of a book to the middle of the next one.
const SPACING = 0.4

type Color = [number, number, number]

let books: { color: Color; height: number }[] = [
  { color: [0.85, 0.3, 0.3], height: 1.4 },
  { color: [0.95, 0.75, 0.3], height: 1.1 },
  { color: [0.35, 0.65, 0.9], height: 1.6 },
  { color: [0.4, 0.75, 0.5], height: 1.25 },
  { color: [0.7, 0.45, 0.85], height: 1.5 },
]

function Book(props: { color: Color; height: number; x: number }) {
  let [out, setOut] = createSignal(false)
  return (
    <Mesh
      geometry={box({ width: 0.35, height: props.height, depth: 1 })}
      material={phong({ color: props.color })}
      position={[props.x, props.height / 2, out() ? PULL : 0]}
      transition={{ position: { duration: 400, bounce: 0.3 } }}
      onTap={() => setOut(!out())}
      castShadow
    />
  )
}

function Shelf() {
  let [angle, setAngle] = createSignal(0)
  onFrame((time) => setAngle((time / TURN_MS) * Math.PI * 2))
  return (
    <Group rotation={[0, angle(), 0]}>
      <For each={books}>
        {(book, index) => (
          <Book
            color={book.color}
            height={book.height}
            x={(index() - (books.length - 1) / 2) * SPACING}
          />
        )}
      </For>
    </Group>
  )
}

render(() => (
  <window title="Shelf">
    <view flex={1}>
      <Scene clearColor={[0.07, 0.07, 0.1, 1]}>
        <PerspectiveCamera fov={50} position={[0, 2.4, 4]} lookAt={[0, 0.6, 0]} />
        <HemisphereLight intensity={0.5} />
        <DirectionalLight direction={[-1, -2, -1]} intensity={1.2} castShadow />
        <Mesh
          geometry={plane({ width: 8, height: 8 })}
          material={phong({ color: [0.2, 0.21, 0.27] })}
          rotation={[-Math.PI / 2, 0, 0]}
        />
        <Shelf />
      </Scene>
    </view>
  </window>
))
```

Save the file. The books turn slowly. Click a book, and it comes out of the
row. Click it again, and it goes back.

A scene has these parts:

- **`Scene`** is an element of the UI. Without a size, it fills the `<view>`
  around it. That `<view>` must have a size, here from `flex={1}`.
- **The camera** is at `position` and looks at the point `lookAt`. The three
  numbers are x (right), y (up) and z (to you).
- **Lights.** A `phong` material is black without a light. Use `unlit` for a
  color that needs no light. The hemisphere light gives some light to all
  sides. The directional light is the sun, and it makes the shadow.
- **`Mesh`** is a visible object: a geometry (the shape) and a material
  (the surface).
- **`Group`** moves all things in it together. Rotations are in radians.

## Two types of motion

The example uses the two types of motion:

| Type | Use it for | Cost |
| --- | --- | --- |
| `transition` | A change to a new value, for example a book that comes out | You set the value one time. The runtime calculates each frame |
| `onFrame` | Motion that does not stop, for example the turn | Your function runs for each frame |

Use `transition` when you can. An app with an `onFrame` draws all the time
and uses more energy. A scene that does not change costs nothing.

## Things that respond

`onTap`, `onPointerEnter`, `onPointerMove` and the other pointer events work
on a `Mesh`, as on an element. An event of a mesh also goes to the `Group`
around it.

## A UI on top of the scene

A scene is an element, so you can put other elements above it:

```tsx nocheck
<view flex={1}>
  <Scene>{/* the scene */}</Scene>
  <view position="absolute" left={16} top={16}>
    <text fontSize={20}>My shelf</text>
  </view>
</view>
```

## Use a model

Put a `.glb` file in `assets/`, for example from Blender. The dev server and
the build convert it to the format of SolidRT. You use the name of the
source file. [Assets](/guides/assets/) tells more about the conversion.

## A 2D scene

For many pictures that move, use a sprite layer. A sprite is a picture with
a position, a size and a rotation. One layer can draw thousands of them,
because it draws all of them in one operation.

Run `bun add @solidrt/2d`. This scene uses the icon of a new project:

```tsx
import { createSignal, decodeImage, For, render } from "@solidrt/core"
import { createAtlas, Sprite, SpriteLayer } from "@solidrt/2d"
import icon from "../assets/icon.png" with { type: "binary" }

const COLUMNS = 6
const ROWS = 4
const CELL = 80
const SIZE = 64

let atlas = createAtlas(decodeImage(icon))
let cells = Array.from({ length: COLUMNS * ROWS }, (_, i) => i)

function Tile(props: { index: number }) {
  let [turns, setTurns] = createSignal(0)
  return (
    <Sprite
      x={((props.index % COLUMNS) + 0.5) * CELL}
      y={(Math.floor(props.index / COLUMNS) + 0.5) * CELL}
      w={SIZE}
      h={SIZE}
      rotation={(turns() * Math.PI) / 2}
      transition={{ rotation: { duration: 400, bounce: 0.3 } }}
      onTap={() => setTurns(turns() + 1)}
    />
  )
}

render(() => (
  <window title="Tiles" alignItems="center" justifyContent="center">
    <SpriteLayer width={COLUMNS * CELL} height={ROWS * CELL} atlases={[atlas]}>
      <For each={cells}>{(index) => <Tile index={index} />}</For>
    </SpriteLayer>
  </window>
))
```

Click a tile, and it turns.

- **An atlas** is the picture that the sprites use. It can hold many small
  pictures. `grid(atlas, 4, 4)` cuts it into 16 frames, and the `frame` prop
  of a sprite selects one.
- **`x` and `y`** are the center of the sprite. The y axis goes down, as in
  the UI.
- **`transition`** works as in 3D.

The package also has tile maps, cameras, text and characters with bones.

## Next steps

- [Performance](/guides/performance/): where each type of work belongs.
- The examples of the packages:
  [2D](https://github.com/wellawaretech/solidrt/tree/main/packages/2d/examples)
  and [3D](https://github.com/wellawaretech/solidrt/tree/main/packages/3d/examples).
