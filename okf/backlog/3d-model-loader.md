---
title: Model loader follow-ups
description: The glTF subset loader (roadmap item 7, shipped 2026-08-26 as parseGltf/createModel at runtime plus the sol tool 3d/model bake; v3 container with retained hierarchy, skins and animation clips plus the JS mixer since 2026-08-31) covers rigged models end to end; still open, each something Three's and Unity's glTF loaders take today, are the compressed real-world meshes (Draco/meshopt), tangents and the second UV set, per-material samplers and merge-by-material (morph targets have their own item); the glTF parse leaving the runtime has its own item.
created: 2026-08-26
---

# Model loader follow-ups

What shipped (documented in `packages/3d/agents/models.md`): a pure
glTF 2.0 subset parser (`parseGltf`: .gltf/.glb, the node hierarchy
retained as a pruned pre-order table with node-local vertices since the
v3 container (2026-08-31; matrix nodes TRS-decomposed, winding flips
baked from the rest pose), flat normals generated, base color
factor/texture, doubleSided applied as `cull: "none"`, MASK as
`alphaTest`, BLEND reported; since 2026-08-31 skins - "skinned" layout,
joints, inverse binds - and animations as baked clips), `createModel`
(the hierarchy as nested Groups - `model.nodes` moves a named subtree -
one `lit` per material with a skinned variant per skinned part, textures
uploaded, `dispose()`), `createMixer` (crossfading clip playback over
the core evaluator of [animation-core](../done/animation-core.md); the
uBones palettes are core-composed at the spatial flush since 2026-09-02), the read convenience
`loadModel`, and the bake: `sol tool 3d/model` writes the
parse as a `.sol3m` container whose payload is the GPU layout. The parse
runs at build time only: the asset build stage runs the bake on a source
named under `assets/`, and the parser is on the build-time entry
`@solidrt/3d/model`, not the runtime's
([3d-gltf-parse-out-of-runtime](../plans/3d-gltf-parse-out-of-runtime.md)).

The measurement that shaped the two-layer split, a vehicle model (32k vertices, 21
parts, 6 PNGs), release client on Linux: `parseGltf` on flux 124 ms
against 22 ms under bun; the whole baked `loadModel` 40 ms, of which the
six PNG decodes are ~31 ms. So the interpreter's interleave-and-bake loop
is ~4 us per vertex - fine for small models, a second for a 280k-vertex
one (the body demo), which is what the bake is for. No native interleave
was added: the bake already removes the cost where it matters.

## Open

Each row names the engines whose glTF path has it; Three (GLTFLoader
with its decoder plugins) and Unity (glTFast) take every one of them.

- **Bake from own geometry, extras, part reuse** shipped 2026-09-22:
  [3d-model-file-bake-and-reuse](../done/3d-model-file-bake-and-reuse.md).

- **Compressed meshes.** KTX2/Basis textures load since 2026-09-29
  (`KHR_texture_basisu`, transcoded on the device:
  [gpu-compressed-textures](../backlog/gpu-compressed-textures.md)).
  Blender exports Draco by default, so real-world files still bounce off
  the parser with a clear error on their meshes. Three (DRACOLoader, MeshoptDecoder,
  KTX2Loader) and Unity (glTFast) decode all three; Godot's importer
  takes none, which is a known hole there, not a precedent. The place for the decoders is the bake
  tool under bun (wasm decoders, no runtime weight), which is the "mature
  loader" half of the direction in
  [3d-differentiators](../notes/3d-differentiators.md): decode there, emit
  the same `.sol3m`.
- **Merge by material.** One part per node keeps identity (picking,
  per-part hide/highlight) at one draw entry per part. Three's
  `mergeGeometries`, Unity's static batching, Godot's mesh merging. A `--merge` bake
  option collapsing parts by material is the roadmap's one-draw-per-material
  leverage for static scenes; `mergeGeometries` covers it at runtime
  meanwhile.
- **Tangents, second UV set.** Dropped today; all three engines carry
  both (glTF TANGENT and TEXCOORD_1, the second set being where
  occlusion and light maps live). The open layout (`withAttribute`)
  has the slots and the parser would emit a wider layout per primitive,
  the way COLOR_0 now lands in aColor (2026-09-10: the "colored" layout,
  or the skinned list plus aColor, and the container writes a custom
  attribute list as its list).
- **Samplers.** Every texture uploads repeat-wrapped, mipmapped and 4x
  anisotropic; per-material wrap/filter is ignored. All three honor the
  glTF sampler (clamp for decals and UI atlases, nearest for pixel art).
- **Morph targets** moved to their own item,
  [3d-morph-targets](../done/3d-morph-targets.md): the loader parses primitive
  targets, sparse accessors and the `weights` channel since 2026-09-11.
- **No glTF parse in the runtime**, and fetched content baked by its
  producer, moved to their own item on 2026-12-21:
  [3d-gltf-parse-out-of-runtime](../plans/3d-gltf-parse-out-of-runtime.md).
