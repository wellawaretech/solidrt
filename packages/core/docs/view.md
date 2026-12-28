# `<view>`

Also available as `<d-view>`, the [detached](/core/detached/) form.

A `<view>` is a box for other elements. It arranges them, moves them, clips them
and gets their input. It is the `<div>` of SolidRT.

```tsx picture=view size=380x120
<view flexDirection="row" gap={16} padding={16} alignItems="center">
  <d-rect color="#1b2440" radius={12} />
  <oval width={44} height={44} color="tomato" />
  <view gap={4}>
    <text color="white" fontWeight={700}>Ada Lovelace</text>
    <text color="#94a3b8" fontSize={14}>Mathematician</text>
  </view>
</view>
```

![A card with a circle, a name and a profession](/images/core/view@2x.png)

A `<view>` does not paint. It has no `backgroundColor` and no `border`. Put a
[`<d-rect>`](/core/rect/) in it, before the other children.

Use `<d-view>` to move or turn a group of detached elements:

```tsx picture=d-view size=380x130
<view height={90}>
  <d-view x={60} y={45} rotate={-0.35}>
    <d-rect
      x={-40} y={-25} w={80} h={50} radius={8} color="#3b82f6"
    />
    <d-text y={-12} anchorX="middle" color="white">Left</d-text>
  </d-view>
  <d-view x={200} y={45} rotate={0.35} scale={1.3}>
    <d-rect x={-40} y={-25} w={80} h={50} radius={8} color="tomato" />
    <d-text y={-12} anchorX="middle" color="white">Right</d-text>
  </d-view>
</view>
```

![Two cards that are turned to the left and to the right](/images/core/d-view@2x.png)

## Props

{{ element view d-view }}

| Prop | Default | Description |
| --- | --- | --- |
| `children` | none | The elements in the view. A `<d-view>` can contain only detached elements. |
| `clipRadius` | `0` | The corner radius of the clip. It needs an `overflow` that clips both axes. |
| `designSize` | none | Gives the content a fixed size, and scales it to the box. Refer to [designSize](#designsize). |
| `backdropFilter` | none | Filters what is below the view, for example a blur. Refer to [backdropFilter](#backdropfilter). |
| `repaintBoundary` | `false` | Keeps the drawing of the content. Refer to [repaintBoundary](#repaintboundary). |
| `antialias` | `true` | Makes the edges in a snapshot smooth. `false` is faster. |
| `freeze` | `false` | Holds the picture of a snapshot while the content changes. |
| `shader` | none | A GPU program over the snapshot of the view. Refer to [Shaders](/core/shaders/#view). |

Only a `<view>` takes this prop:

{{ element view }}

| Prop | Default | Description |
| --- | --- | --- |
| `onScroll` | none | Runs when the scroll offset of the view changed. Refer to [Measuring](/core/layout/#measuring). |

The two forms also take these props:

- [Transforms](/core/transforms/): `x`, `y`, `rotate`, `scale`, `opacity` and
  the scroll offsets.
- [Input](/core/input/): pointer, wheel and key handlers, `cursor`, `label`.
- [Transitions](/core/transitions/): `transition` animates a change of a prop.

A `<view>` also takes the [layout](/core/layout/) props and `onResize`. It is a
flex container, and its children are in a column.

A `<d-view>` has no box, and it takes no layout props. Its `x` and `y` are
transforms: they move the full group. The `0, 0` of a `<d-view>` is the point
that its children are relative to, and also the point that it turns about.

## designSize

`designSize={[width, height]}` gives the content a coordinate system of a fixed
size. The runtime scales the content to the box, with the same scale on both
axes, and puts it in the center. All that is in the view uses the design size:
the layout, the text, the drawing and the pointer events.

```tsx picture=view-design-size size=380x130
<view flexDirection="row" gap={20} alignItems="center">
  <view designSize={[200, 180]} height={90}>
    <d-rect radius={20} color="#1f6feb" />
    <d-text
      x={100} y={60} anchorX="middle" fontSize={48} color="white"
    >
      200
    </d-text>
  </view>
  <view designSize={[200, 180]} height={45}>
    <d-rect radius={20} color="#1f6feb" />
    <d-text
      x={100} y={60} anchorX="middle" fontSize={48} color="white"
    >
      200
    </d-text>
  </view>
</view>
```

![The same drawing in two sizes](/images/core/view-design-size@2x.png)

Use it for a diagram, a game board, a slide, or the output of `parseSvg`.

The view gets its size as an image does. Its own size is the design size. With
only a `width` or a `height`, the other one follows from the ratio. In a row,
set `alignSelf="flex-start"` to prevent that the row stretches it.

## Clipping

`overflow="hidden"` cuts the content at the box, and `clipRadius` makes the
corners of that cut round:

```tsx picture=view-clip size=380x130
<view width={160} height={90} overflow="hidden" clipRadius={24}>
  <d-rect color="#1f2a44" />
  <d-oval x={90} y={20} w={120} h={120} color="tomato" />
</view>
```

![A circle that is cut by a box with round corners](/images/core/view-clip@2x.png)

`overflow` is a layout prop. Thus, only a `<view>` has it, and `clipRadius` has
no effect on a `<d-view>`.

To show an image with round corners, set `radius` on the
[`<texture>`](/core/texture/). This is faster than a clip.

## backdropFilter

`backdropFilter` changes the pixels that are already below the view. The most
frequent use is frosted glass:

```tsx picture=view-backdrop size=380x130
<view height={90}>
  <d-oval x={20} y={5} w={80} h={80} color="tomato" />
  <d-oval x={120} y={5} w={80} h={80} color="#3b82f6" />
  <view
    position="absolute"
    left={60}
    top={20}
    width={200}
    height={50}
    overflow="hidden"
    clipRadius={12}
    backdropFilter={{ blur: 10 }}
  >
    <d-rect color="#ffffff30" />
  </view>
</view>
```

![A panel of frosted glass over two circles](/images/core/view-backdrop@2x.png)

{{ fields packages/core/src/types.d.ts FilterProps }}

| Field | No change | Description |
| --- | --- | --- |
| `blur` | `0` | The radius of the blur, in pixels. |
| `grayscale`, `sepia`, `invert` | `0` | The amount of the effect. `1` is the full effect. |
| `saturate`, `brightness`, `contrast` | `1` | `0.5` is half, and `2` is two times. |
| `hueRotate` | `0` | The angle, in radians. |

The runtime applies the blur first. Then it applies the colors, in this order:
grayscale, sepia, saturate, hue, brightness, contrast, invert.

A filter needs an extra copy of the pixels in each frame. Use it for some
panels, not for each row of a list. In a view with
`repaintBoundary="snapshot"`, it can only see the content of that view.

## repaintBoundary

The runtime can keep the drawing of a view and use it again. Use this for heavy
content that does not change, beside content that changes in each frame:

| Value | What the runtime keeps | Cost |
| --- | --- | --- |
| `true` | The list of what to draw. | Almost none. |
| `"snapshot"` | The pixels, as a texture. | The memory of the texture. A change of the content or of the size draws all of it again. |

A snapshot cuts what is outside the box of the view. On a `<d-view>`, this is
the [inherited box](/core/detached/#inherited-box). When a parent scales the
view, the picture is not sharp until the scale stops.

When a view is larger than the largest texture of the GPU
(`limits.maxTextureSize`), the runtime draws it without a snapshot.

These props apply only to a snapshot:

- **`antialias={false}`** draws paths and turned edges without smooth edges.
  Text, rectangles and round corners look the same. It is faster.
- **`freeze`** holds the picture while the content changes. Use it for a
  gesture over live content, or for a page transition. The input still goes to
  the live content.
- **`shader`** changes the pixels with a GPU program. Refer to
  [Shaders](/core/shaders/#view).

`snapshotTexture(ref)` gives the snapshot as a [texture](/core/texture/) id.
