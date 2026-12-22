---
title: 3D roadmap - toward Three.js parity
description: A ranked list of what @solidrt/3d still needs to be practically comparable to Three.js, ordered by structural leverage first and then by the research staging, each entry checked off when the capability is delivered.
created: 2026-08-06
---

# 3D roadmap

One place to rank `@solidrt/3d` against the obvious benchmark. This file owns
the **destination**, the **order**, and one checkbox per entry.

The checkbox is deliberate and its scope is narrow. An entry here is a
capability, which usually spans several okf items and library work that has no
okf item at all - so nothing else in the repo records whether that capability is
delivered. What this file must never do is mirror the state of the items it
links to: no `[done]`/`[open]` beside a link, because the directory that item
sits in already says it, and a second copy rots the way a status field rots.
Checking a box also means deleting the paragraph describing what was built -
that belongs in `packages/3d/AGENTS.md`. Keep only what still points forward: a
deliberate non-goal, or a sub-form left for later.

What already exists is documented where it is used, not here:
`packages/3d/AGENTS.md` (usage and traps) and `packages/3d/examples/`.
The design rationale lives in the research notes and stays there:
[scene-graph-3d](../notes/scene-graph-3d.md) (architecture and staging),
[3d-differentiators](../notes/3d-differentiators.md) (where the native model
can end up ahead, and the ranking philosophy this file inherits),
[declarative-gpu](../notes/declarative-gpu.md) (the layering rules).

"Parity" here is practical parity - the common 3D needs of an app covered
without writing GLSL - not feature-count parity with a decade of accumulation.
Per the differentiators note, items that compound a structural advantage rank
above items that merely close distance, which is why the top of the list is not
what a feature checklist would pick.

## The ranked list

Numbers are permanent ids: entries are never renumbered, so the cross-references
between them keep resolving. A checked box means the capability is delivered -
what it delivered is documented in `packages/3d/AGENTS.md`, not here.

1. [x] **Camera off the O(scene) path: per-entry uModel + target-shared
   uViewProj.** Engine:
   [gpu-shared-draw-params](../done/gpu-shared-draw-params.md). Its sampler
   half (`setTargetTextures`, shared target-level bindings) is the binding
   channel items 14 and 15 consume.
2. [x] **The standard uniform set and the exported-GLSL policy.** Engine:
   [gpu-shared-draw-params](../done/gpu-shared-draw-params.md).
   `@solidrt/3d/glsl` is the shared source item 5's lit material classes are
   also built from, so custom materials never become second-class. The
   app-writable channel and the camera basis followed in
   [3d-material-uniform-plumbing](../done/3d-material-uniform-plumbing.md).
3. [x] **UI as live 3D content.** Engine:
   [snapshot-boundary-texture-id](../done/snapshot-boundary-texture-id.md)
   (landed 2026-08-23: `snapshotTexture(ref)`). Routing pointer events back
   through a mesh into the mapped subtree stays with item 4.
4. [x] **Picking.** Delivered 2026-08-23 with stage 2 of
   [spatial-core](../done/spatial-core.md): index and triangle
   narrowphase in core, hits carry `face`/`uv`/`normal`. Routing events
   into a UI subtree mapped onto a mesh stays with item 3.
5. [x] **Lights and lit materials (lambert/phong).** Engine:
   [gpu-uniform-arrays](../done/gpu-uniform-arrays.md). Library landed
   2026-08-23 (`lit`, light NODES with transform inheritance, triplanar
   as an option - see `packages/3d/AGENTS.md`). Left for later, on
   demand: `emissive` (landed 2026-08-31 with the surface maps) and a
   fresnel rim option. Spot and point lights landed 2026-09-02: the
   typed light list (`uLightType`/`uLightPos`/`uLightParams`,
   core-driven position slots via the spatial core's Position
   projection), Three's windowed inverse falloff, `MAX_LIGHTS` raised
   to 8 with the shadow-slot budget decoupled (`MAX_SHADOW_MAPS` = 8,
   its own constant). The cap `MAX_LIGHTS`
   is an app-level tunable candidate in
   [app-runtime-config](../backlog/app-runtime-config.md).
6. [x] **Transparency.** Done 2026-08-17: engine `blend: "multiply"` and
   `"alpha"` ([gpu-pipeline-blend-modes](../backlog/gpu-pipeline-blend-modes.md)),
   library `transparent: true` materials + scene-owned back-to-front sort +
   `renderOrder` ([gpu-alpha-translucency](../done/gpu-alpha-translucency.md)).
   Premultiplied settled by the pixel contract.
7. [x] **Real models: a glTF subset loader.** Shipped 2026-08-26 as two
   layers, both in the package (the CLI gained only the generic `sol tool`
   runner): the primitive `parseGltf` + `createModel`, and the bake
   `sol tool 3d/model` writing the same parse as a `.sol3m` for `loadModel`.
   Since the asset build stage the parse runs at build time only (the
   stage runs the bake; `parseGltf` is on `@solidrt/3d/model`, not the
   runtime entry).
   The bake exists because of a measurement, not a principle: 124 ms of
   interpreter time per 32k vertices against 40 ms for the whole baked load.
   Left, demand-gated, in [3d-model-loader](../backlog/3d-model-loader.md):
   Draco/meshopt and KTX2 decoding in the bake, merge-by-material,
   vertex colors, runtime-fetched content. KTX2 has an engine half the bake
   cannot supply on its own -
   [gpu-compressed-textures](../backlog/gpu-compressed-textures.md), the
   ETC2 upload path `createTexture` does not have.
8. [x] **Mipmaps.** Engine: [gpu-mipmaps](../done/gpu-mipmaps.md) (landed 2026-08-23: `mipmap: true` on texture creation).
   Textured models alias immediately at minification; the one engine item
   staging step 3 (real models) still needs.
9. [x] **MSAA on pipeline targets.** Engine (landed 2026-08-23, `samples` on the target):
   [gpu-target-antialiasing](../done/gpu-target-antialiasing.md).
   Silhouette jaggies are the dominant artifact on filled geometry.
10. [ ] **Geometry breadth and the vertex-layout ceiling.** Library. Still
    demand-gated: closed sweep loops (twist reconciliation around a loop)
    and further named layouts (tangents, skin weights) when items 7 and 16
    force them; the capsule landed as a sphere-grid primitive
    ([3d-capsule-primitive](../done/3d-capsule-primitive.md)). The
    direction stays a small set of named layouts, not an open
    BufferGeometry-style model.
11. [x] **Rotation: aiming and quaternions.** Library. Only on-demand sugar is
    left (`rotateOnAxis`-style wrappers are one-liners over `quatMultiply`;
    name each against Unity, glam and Godot alongside Three, per the
    `quatFromTo` rename). Two constraints that outlive the work: `lookAt` is a
    node MUTATOR, not a function returning a rotation - one that returned a
    rotation would be representation-coupled, so do not add one. And
    `setTransform(node, { matrix })` is deliberately NOT in this item: a raw
    local matrix bypasses `compose()`, so it needs either a lossy decompose or
    a second matrix-mode node path beside the position/rotation/scale
    dirty-flag model.
12. [x] **Instanced mesh sugar, and billboards.** The instancing half
    shipped 2026-08-19: `shaderMaterialClass({ instanceAttributes })` makes
    an instanced material, `createInstancedMesh(geometry, material,
    records, count?, { bounds? })` carries the record buffer (plus
    `setInstances` / `setInstanceCount` / `disposeInstances` and the
    `<InstancedMesh>` component), the visibility switch restores the record
    count instead of writing 1, and picking takes explicit population
    `bounds` (records are opaque, so without them the mesh simply has no
    leaf). One draw entry and one uModel covering N instances is the
    standing answer to the churn workloads (particles, projectiles,
    streamed scatter - a chunk-streamed forest at hundreds of instances
    per chunk was the demand evidence, previously only possible by
    shimming the entry swap by hand). The billboard half shipped
    2026-08-26 as Three's vocabulary, not drei's: `sprite()` material +
    `createSprite` / `<Sprite>`, the facing done in the vertex stage off
    the shared camera basis (`billboard: "full"` default, or `"fixed-y"` -
    yaw only, the upright tree/character sprite every engine but Three
    has). `transparent` defaults to true on sprites (Three's SpriteMaterial
    default). Deferred to demand: `rotation`/`center`, constant screen
    size (`sizeAttenuation: false`), and an instanced sprite fleet -
    `shaderMaterialClass({ instanceAttributes })` plus the AGENTS.md
    billboard recipe already covers the last.
13. [x] **Camera and control breadth.** Orthographic camera, orbit and
    first-person controls - see `packages/3d/AGENTS.md`. First-person
    rides engine [relative-mouse-input](../done/relative-mouse-input.md).
    The follow source (Cinemachine's Orbital Follow shape) and the
    occlusion constraint (a hook on the control, the component wiring
    it from the scene) are shaped on the orbit control in
    [camera-controls](../design/camera-controls.md) and
    [camera-and-controls-extensions](../done/camera-and-controls-extensions.md);
    the earlier deferral until a third-person game asks is withdrawn.
14. [x] **Environment tier: skybox, reflection/environment maps.** The
    skybox and `vRay` background, `setEnvironment`, the HDR asset path
    (`sol tool 3d/environment`, `loadEnvironment`), reflection probes,
    the GPU GGX prefilter and `bakeBackground`, half float where the
    device renders it - all documented in `packages/3d/AGENTS.md`. Design
    and the Three/Godot/Unity comparison:
    [3d-environment](../done/3d-environment.md); engine halves
    [gpu-cube-maps](../done/gpu-cube-maps.md),
    [gpu-cube-render-targets](../done/gpu-cube-render-targets.md),
    [gpu-half-float-format](../done/gpu-half-float-format.md). What
    remains is additive - SH9, `aoMap`, a packed .sol3e payload,
    `loadCubeImages`. Two settled constraints outlive the work: the cube
    convention is "a cube holds what a lookup returns" (no shader flip),
    and a prefilter always writes a second cube, never in place.
15. [x] **Shadow maps.** Directional, spot and point casters, instanced and
    skinned casters, hardware-compared sampling - all documented in
    `packages/3d/AGENTS.md`. Design and staging:
    [3d-shadow-maps](../done/3d-shadow-maps.md),
    [gpu-sampleable-depth](../done/gpu-sampleable-depth.md),
    [gpu-depth-compare-sampling](../done/gpu-depth-compare-sampling.md),
    [3d-point-light-shadows](../done/3d-point-light-shadows.md),
    [3d-instanced-shadow-casters](../done/3d-instanced-shadow-casters.md).
    The multi-view shape this forced (`scene.createView`) is also what
    split-screen, minimaps and override-material passes use. Cascades
    landed too ([3d-shadow-cascades](../done/3d-shadow-cascades.md));
    what stays open there is the split ratios
    ([3d-shadow-cascade-splits](../backlog/3d-shadow-cascade-splits.md)).
    The composition trap for custom materials closed with the scene set
    ([3d-custom-material-scene-effects](../done/3d-custom-material-scene-effects.md)).
    The depth-func option
    ([gpu-depth-func](../backlog/gpu-depth-func.md)) turned out not to be
    a dependency.
16. [x] **Skinning and morph targets.** Skinning shipped 2026-08-31 with
    the model loader's skins and the JS mixer, and moved to float-texture
    palettes 2026-09-01 (`uBones` an rgba32f texture sized to the rig,
    texelFetched in the vertex stage - built on
    [gpu-float-texture-formats](../done/gpu-float-texture-formats.md) -
    so the MAX_JOINTS uniform-array cap is retired; see
    `packages/3d/AGENTS.md`). Palette composition moved into the spatial
    core 2026-09-02 (the `TextureSlot` sink: joints bound row by row with
    their inverse bind, palettes composed and uploaded at the flush,
    `updateSkins` deleted, identical skins deduped). Morph targets
    shipped 2026-09-11 ([3d-morph-targets](../done/3d-morph-targets.md)):
    deltas packed sparse by vertex into one rgba32f texture per geometry,
    weights a node register the core publishes as a row of a weights
    texture through the same palette sink - written by `setMorphWeights`,
    by clip weights tracks through the mixer, by a `weights` lane of the
    node transitions, and per instance by the instance index. The
    crowd-scale evaluator is
    [animation-core](../done/animation-core.md), not this item
    (clip evaluator DELIVERED 2026-09-03; the crowd tier is open until an
    app pushes it).
17. [x] **PBR and the color-space decision.** Linear-only lighting, the
    `standard` material, the HDR asset path and half-float probes
    ([3d-environment](../done/3d-environment.md)), then the scene buffer
    and resolve pass
    ([3d-hdr-scene-buffer](../done/3d-hdr-scene-buffer.md)) - all
    documented in `packages/3d/AGENTS.md` (Color). The runtime's pixel
    contract stays non-linear RGBA8 with the sRGB and half-float formats
    as the opt-in decode: the library resolves into it. Additive on
    demand: SH9, `aoMap`, a packed .sol3e payload
    ([3d-environment-additive](../backlog/3d-environment-additive.md));
    the stock bloom and the AgX/Neutral curves sit on the resolve
    already.
18. [x] **Scene background.** Deferred within the item: the texture-id form (a
    reserved non-breaking union widening - decide fit semantics when a
    consumer arrives). The boundary with item 14 stands: a camera-linked
    background (skybox) is the cube-map case, this was the screen-space one.
    Note for the proving-ground demo: its ground FADES over the backdrop,
    which needs item 6's blend factors before the two layers can merge.
    Settled 2026-09-02 with the environment tier's stage 1
    ([3d-environment](../done/3d-environment.md)): the directional
    background is SANCTIONED. The vertex stage hands the fragment `vRay`
    (a world-space view ray rebuilt from the new shared `uInvViewProj`),
    the background may declare `uCamPos` and any `scene.setParams` name,
    and the docs say so; a skybox `{ cube, intensity?, rotation? }` is
    the object form of the same slot. The 2D image form stays reserved.
19. [x] **Scene scale.** The walk in core
    ([spatial-core](../done/spatial-core.md), stage 1) and frustum
    culling as the draw sink's per-target gate, with pose-following
    bounds for skinned parts - see `packages/3d/AGENTS.md`. What stays
    forward-looking: the cull sweep is linear over the nodes with sinks
    on a moved target (microseconds at thousands of nodes); a BVH-walked
    sweep is the same behavior at a better cost curve, for when a profile
    shows the linear one. A JS form stays ruled out, not deferred. Level
    of detail is item 22.
20. [x] **Geometry as data: transform, merge, public bounds.** Library:
    [3d-geometry-ops](../done/3d-geometry-ops.md) (shipped 2026-08-19). Sits in numeric
    order rather than with the geometry items because ids are permanent,
    not positional, and Markdown renumbers an ordered list by position:
    the source number is the one every cross-reference means, so it must
    also be the rendered one. The generators build geometry and
    nothing can move or combine it, so a static scene costs one node, one
    draw entry and one `uModel` write per part - the per-frame walk this
    whole ranking is organised around. Baking placement into vertices
    collapses a static scene to one mesh per material, which is structural
    leverage on the interpreter, not a micro-optimisation. Pure array math,
    no engine call. Carries the two already-written-but-unexported helpers
    (`geometryBounds`, `rayBoxDistance`) along with it.
21. [x] **Surface maps on `lit`: normal, emissive, specular, light maps,
    UV transform.** Library:
    [3d-surface-maps](../done/3d-surface-maps.md) (shipped 2026-08-31).
    Normal mapping is derivative-based, so item 10's tangent layout was
    NOT needed and returns only as a quality option if mirrored-UV seams
    show up in a real model; item 17's lighting model and color-space
    decision stay untouched.
22. [x] **Level of detail.** Core, a gate beside item 19's culling,
    by projected size per target, with per-instance levels for
    populations and a dithered cross-fade - see `packages/3d/AGENTS.md`
    (Level of detail); record in [3d-lod](../done/3d-lod.md). Left
    deliberately: mesh simplification stays a bake-tool job (a model
    part carrying levels should load as an LOD group without authoring
    when it comes), per-instance fades, impostor baking, HLOD.
23. [x] **Collision without a physics engine: overlap, sweep,
    move-and-slide.** Core queries over the spatial index picking already
    uses (sphere, capsule and box; exact sweeps), `scene.overlap` /
    `scene.sweep`, and `moveAndSlide` over them, documented in
    `packages/3d/AGENTS.md` (Collision) with `examples/collision.tsx`
    and the `collision-check` rig. Record in
    [spatial-collision-queries](../done/spatial-collision-queries.md);
    rigid-body dynamics are a custom runtime module
    ([physics-core](../done/physics-core.md)).

## Not in scope

Deliberately left behind, per the scope section of scene-graph-3d:
multi-backend abstraction (GLSL ES 3.00 is a settled bet), shader node
graphs / TSL, a WebGL-style global-state renderer, and a post-processing
composer (the window shader and `<texture blendMode>` compositing already
cover that tier).
