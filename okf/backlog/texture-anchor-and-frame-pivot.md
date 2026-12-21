---
title: Place an image by a point inside it - an anchor on textures and sprites, a pivot on frames
description: A texture element is placed by its top-left corner and a 2d sprite by its center, so a cut-out part that must sit with one point on a joint needs offset arithmetic in every part and an extra view per joint; add an anchor on core textures and 2d sprites, and a pivot on 2d Frame that the sprite's anchor defaults to.
created: 2026-12-21
---

# Place an image by a point inside it

## Symptom

A cut-out character is a tree of joints, each with an image part whose
attachment point (a shoulder, a hip) sits on the joint. In core, a
`<d-texture>` is placed by its top-left corner, so every part needs
`x = jointX - attachX` and every joint an extra `<d-view>` to carry the
rotation. In 2d, a sprite is placed by its center and turns about it
(`SpriteOptions` in `packages/2d/src/layer.ts`), so the same arithmetic
moves into the sprite's position and a group per joint.

The attachment point is a fact about the drawing: true wherever it is
drawn. Today it lives as constants in the code that draws it.

## Prior art

- PixiJS: `sprite.anchor` (0..1 of the size) for placement, a separate
  pixel `pivot` for rotation.
- Phaser `setOrigin` (0..1, default center); SpriteKit and Cocos2d
  `anchorPoint` (0..1, default center).
- Godot `Sprite2D.centered` + `offset`.
- Unity: a pivot per sprite, set at import and kept with the sprite.
- Spine and DragonBones place each image at an offset from its bone;
  TexturePacker and Starling maps carry a pivot per frame.

The shared shape: a placement point in normalized units of the drawn
size, and a per-frame default that travels with the atlas.

## What exists

Core has the rotation half: `originX`/`originY` on a view (Pixi's
`pivot`). The placement half is missing in both packages. Note that core
text already uses `anchor` for `"start" | "middle" | "end"`; the plan
decides the name so one word does not mean two things.

## Work

- Core: a placement anchor on the texture element (`<texture>` and
  `<d-texture>`), normalized 0..1 of the drawn box: "this point of the
  image sits at x/y". Placed at a joint view's origin, the image turns
  about that point with no offset arithmetic. Decide how it composes with
  `fit` and with `originX`/`originY`.
- 2d: the same anchor on sprites (same name, same units), default the
  center so nothing changes for existing sprites without a frame pivot.
- 2d: an optional `pivot` on `Frame` (normalized to the frame rect), set
  by `namedFrames` input and by the atlas map import
  ([2d-atlas-map-import](2d-atlas-map-import.md)). A sprite with no
  anchor of its own takes its frame's pivot; `flipX`/`flipY` mirror it.
- Look sideways: 3d billboards and text in 3d, and the other core paint
  elements that place a box (shapes, `<shader>`), take the same anchor
  if they have the same need, or the plan records why not.
- Picking, culling and the screen-size clamp follow the anchored box.

## Done looks like

A two-joint arm draws in core with one view per joint and no offset
arithmetic, and in 2d with one group per joint, both from frames whose
pivots came from data. Tests cover the anchor in both packages, the frame
pivot default, flips, and picking.
