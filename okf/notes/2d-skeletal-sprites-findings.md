---
title: Findings of the 2d skeletal sprites item
description: What building skeletal sprites showed: the shared map readers refuse rotated regions, a real DragonBones export needs bones that do not inherit rotation and IK, the layer's own pipeline bounds the attribute budget before a skeleton can.
created: 2026-12-23
---

# Findings of the 2d skeletal sprites item

From [2d-skeletal-sprites](../done/2d-skeletal-sprites.md).

- The packer map readers refuse a rotated region (`texturePackerFrames`,
  `starlingFrames` and now `dragonBonesFrames` in
  `packages/2d/src/atlas-map.ts`: "is rotated. Export the sheet without
  rotation"), and a frame table has no rotation field. So no rotated
  region reaches the skeleton bake: the bake resolves trims into the
  vertices, and a rotated region ends in the map reader's error, which
  the tool test pins.
- A frame table (FrameEntry) holds no page size, and the tool reads no
  page image, so the bake cannot write normalized UVs: the vertices hold
  page pixels and the skinned stage scales them by the page's size
  (`uPages`, from the Atlas at addSkeleton).
- bun records a workspace package's `peerDependencies` (and
  `optionalPeers`) in `bun.lock`'s workspaces block, so an optional peer
  of `@solidrt/2d` changes the lock file.
