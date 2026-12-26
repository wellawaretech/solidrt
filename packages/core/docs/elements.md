# Elements

The two elements that give the structure are `window` and `view`. They do not
paint. `window` is the root. `view` is a box that lays out, clips, transforms
and gets input. All that you can see comes from the
[drawing](/core/drawing/) and [text](/core/text/) elements in them.

## window

An app has one window. It is the root of the tree. It takes these props:

- The [layout](/core/layout/) props. Thus, the window is the outermost flex
  container.
- The [pointer](/core/input/) and key props. Key events always end at the
  window root. Thus, handle the keys for the full app here.

{{ decl packages/core/src/types.d.ts WindowProps }}

The `shader` prop runs a GPU program over the finished frame. This is the
last step before the screen. Refer to [shaders](/core/shaders/).

## view

A `view` does not paint, thus it has no `backgroundColor`. Put a `rect`
behind the content. A shape without its own geometry fills the layout box
that it is in.

```tsx
<view padding={16} alignItems="center">
  <rect color="#1b2440" radius={12} />
  <text color="white">Boxed</text>
</view>
```

The props of a view are in two parts. `ViewOwnProps` is all that a view has
in addition to layout. The detached `d-view` takes only this part:

{{ decl packages/core/src/types.d.ts ViewOwnProps }}

The laid-out `view` takes this part and the layout props:

{{ decl packages/core/src/types.d.ts ViewProps }}

These props are important:

### designSize

`designSize` gives the view a coordinate system with a fixed design size. The
runtime scales it to fit in the box of the element. The scale is the same on
both axes, and the content is in the center.

All that is in the view uses design units: the layout, the paint and the
input. The view sizes itself as a replaced element does (an image in CSS). Its
intrinsic size is the design size.

Use it for these things:

- The output of `parseSvg`.
- A `d-*` subtree that you made in fixed units.
- A full laid-out panel that must scale and keep its layout.

### repaintBoundary

`repaintBoundary` keeps the display list of the subtree. With the value
`"snapshot"`, it also keeps the pixels of the subtree.
`antialias={false}` rasterizes these pixels without antialiasing.

Use a boundary when heavy static content is adjacent to content that changes
in each frame.

On a `d-view`, the snapshot has the size of the inherited frame. This is the
box of the nearest laid-out ancestor, or the design size in a `designSize`
view.

`freeze` holds the picture of a snapshot while its subtree continues to
change. Use it for a gesture over live content, for example a zoom-out over
live tiles, or a page transition.

### clipRadius

`clipRadius` makes the corners of the clip round. It has an effect only when
`overflow` is not `visible`.
