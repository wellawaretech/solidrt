# `<texture>`

Also available as `<d-texture>`, the [detached](/core/detached/) form.

A `<texture>` shows pixels that are on the GPU: an image, a camera, a video, or
the output of a shader. `src` is a texture id, never a URL. `createImage` loads
an image and gives its id:

```tsx picture=texture size=380x130
import { createImage, Loading } from "@solidrt/core"
import logo from "./logo.png" with { type: "binary" }

function Logos() {
  let image = createImage(logo)
  return (
    <Loading fallback={<text>Loading...</text>}>
      <view flexDirection="row" gap={20}>
        <texture src={image()} width={90} height={90} />
        <texture
          src={image()} srcX={24} srcY={24} srcW={48} srcH={48}
          width={90} height={90} radius={45}
        />
        <texture src={image()} width={90} height={90} opacity={0.3} />
      </view>
    </Loading>
  )
}

<Logos />
```

![An image three times: normal, the center of it in a circle, and transparent](/images/core/texture@2x.png)

Use `<d-texture>` to draw an image at a position. This example shows one part of
the image, at twice its size:

```tsx picture=d-texture size=380x130
import { createImage, Loading } from "@solidrt/core"
import logo from "./logo.png" with { type: "binary" }

function Part() {
  let image = createImage(logo)
  return (
    <Loading fallback={<text>Loading...</text>}>
      <d-texture
        src={image()} x={20} y={20} srcX={48} srcY={0} srcW={48}
        srcH={48} w={96} h={96}
      />
    </Loading>
  )
}

<Part />
```

![The top right part of an image](/images/core/d-texture@2x.png)

## Props

{{ element texture d-texture }}

| Prop | Default | Description |
| --- | --- | --- |
| `src` | none | The texture id. |
| `fit` | `"fill"` | How the pixels fill the box, as `object-fit` in CSS. The pixels are always in the center. |
| `radius` | `0` | The corner radius. An array gives each corner: top left, top right, bottom right, bottom left. |
| `srcX`, `srcY` | `0` | The top left of the part to show, in pixels of the texture. |
| `srcW`, `srcH` | the size of the texture | The size of the part to show, in pixels of the texture. Set them when you set `srcX` or `srcY`. |
| `opacity` | `1` | From 0 to 1. A lower value makes the image more transparent. |
| `blendMode` | `"source-over"` | How the pixels combine with the pixels below them. Use it for two textures that are on top of each other. Refer to [Blend modes](/core/paint/#blend-modes). |
| `params` | none | The uniforms of the shader target in `src`. Refer to [Uniforms](/core/gpu/#uniforms). |

The two forms also take these props:

- [Input](/core/input/): pointer, wheel and key handlers, `cursor`, `label`.
- [Transitions](/core/transitions/): `transition` animates a change of a prop,
  for example `opacity`.

Without a `src`, the element holds the `params`, and writes them when the `src`
arrives. A target that does not have one of the names throws an error.

After a change of `src`, the new target gets the same `params`. It ignores a
name that it does not have, and a value that does not agree with its type. When
`params` changes together with `src`, put `src` first in the JSX. The runtime
writes the props in that order, and it checks each name against the current
target.

The values belong to the target. When you set `params` to `undefined`, the
target keeps its last values, but the next target gets none.

## Fit

`fit` does not change the box, only the pixels in it:

```tsx picture=texture-fit size=380x150
import { createImage, For, Loading } from "@solidrt/core"
import logo from "./logo.png" with { type: "binary" }

function Fits() {
  let image = createImage(logo)
  return (
    <Loading fallback={<text>Loading...</text>}>
      <view flexDirection="row" gap={14}>
        <For each={["fill", "cover", "contain"] as const}>
          {(fit) => (
            <view gap={8} alignItems="center">
              <view width={104} height={64}>
                <d-rect color="#1f2a44" />
                <d-texture src={image()} fit={fit} />
              </view>
              <text color="white" fontSize={14}>{fit}</text>
            </view>
          )}
        </For>
      </view>
    </Loading>
  )
}

<Fits />
```

![An image in three boxes: stretched, cropped, and with empty sides](/images/core/texture-fit@2x.png)

| Value | What it does |
| --- | --- |
| `"fill"` | Stretches the pixels to the box. |
| `"cover"` | Keeps the ratio and fills the box. It cuts what does not fit. |
| `"contain"` | Keeps the ratio and shows all pixels. The rest of the box stays empty. |
| `"none"` | Does not scale the pixels. |
| `"scale-down"` | As `"contain"`, but never larger than the pixels. |

The full box gets the pointer events, also the empty part.

## Position and size

A `<texture>` has the size of its pixels, as an `<img>` has in HTML. Give one of
`width` and `height`, and the other one follows. All [layout](/core/layout/)
props apply.

In a flex container, `alignItems` is `"stretch"` by default. It also stretches
a texture. To prevent this, set `alignSelf="flex-start"`.

A `<d-texture>` takes its position and its size as props, in the coordinates of
its parent:

{{ element d-texture }}

| Prop | Default | Description |
| --- | --- | --- |
| `x`, `y` | `0` | The position of the anchor point of the box. |
| `w` | [inherited](/core/detached/#inherited-box) | The width. |
| `h` | [inherited](/core/detached/#inherited-box) | The height. |
| `anchorX`, `anchorY` | `0` | The [anchor](/core/detached/#anchor): which point of the box is at `x`, `y`. `0.5` is the center. |

## Cropped frames

A sheet packer can remove the empty edges of a frame. To draw such a frame, use
the part that is left: give it as `srcX`, `srcY`, `srcW`, `srcH`, `w` and `h`.
Then calculate an anchor for this smaller part:

`anchorX = (frameAnchorX * sourceW - offsetX) / cropW`

| Value | What it is |
| --- | --- |
| `frameAnchorX` | The anchor of the full frame, as a fraction. |
| `sourceW` | The width of the full frame. |
| `offsetX` | The position of the smaller part in the full frame. |
| `cropW` | The width of the smaller part. |

Do the same on y. The [2D](/extensions/2d/) extension does this for you.

## Where textures come from

| Source | Use it for |
| --- | --- |
| `createImage(source)` | A URL, or the bytes of an image file. It is async, thus read it in a `<Loading>`. |
| `decodeImage` and `createTexture` | The bytes of an image file, without a `<Loading>`. |
| `createCamera()` from `@solidrt/core/camera` | The live picture of a camera. |
| `createVideo()` from `@solidrt/core/video` | The frames of a video. |
| `createShaderTexture` and the other [GPU](/core/gpu/) functions | Pixels that a shader calculates. |
| `snapshotTexture(ref)` | The pixels of a [`<view>`](/core/view/#repaintboundary) in the app. |
