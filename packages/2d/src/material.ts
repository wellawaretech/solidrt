// Materials: GLSL paired with pipeline state, attached to a LAYER - the
// layer is the batch (its atlases bound together, N quads in one draw per
// view), so the material sits on the thing that is one draw entry, as
// @solidrt/3d's sits on the mesh. Two 2d sprites with different materials
// are two layers, which is also how you order them (an additive glow
// layer draws over the scene layer). Deduped hard, the 3d way: one
// program per material CLASS and atlas list met (the fragment set is
// generated per atlas list, spriteSource), one render pipeline per
// instance-layout list met on top (the node layer binds a pose and a
// sprite buffer, the records and tile layers one record buffer; a
// pipeline is program + attribute list, so the program never recompiles
// for another layer kind), created lazily at first use and kept for the
// class's lifetime. A material INSTANCE is the params and sampler
// bindings it contributes to every view and chunk target of its layer.
//
// Three tiers of custom look, the same three as @solidrt/3d's: a custom
// vertex stage under the stock fragment (shaderMaterialClass with
// unlitFragment from ./glsl), a `surface` function inside the stock
// material (unlit's prelude/surface slot over the Sprite struct), or a
// fragment of your own over the layer's set (shaderMaterialClass). Per-
// sprite data for any of them is the material's `instanceBuffers`: an
// app-owned style record per sprite in any vertex format, written with
// setInstanceStyle / instanceAttribute / records(layer, stream), the 3d
// vocabulary unchanged.
//
// `blend` is pipeline state and lives here, as in 3d; the deliberate
// asymmetry is that 3d's `blend` implies `transparent` and the scene's
// back-to-front sort, while a layer has no depth and draws in record
// order, so nothing sorts.
import { compileShader, createBuffer, createRenderPipeline, destroyBuffer, destroyProgram, destroyRenderPipeline, destroyShader, encodeRecord, checkLayout, layoutComponents, layoutKey, linkProgram } from "@solidrt/core/gpu"
import type { BlendMode, BufferId, ProgramId, RenderPipelineId, ShaderParams, TextureBindings, VertexAttribute, VertexBufferLayout } from "@solidrt/core/gpu"
import { forwardedName, LAYER_ATTRIBUTE_NAMES, POSE_ATTRIBUTES, SKINNED_SPRITE_ATTRIBUTES, skinnedVertex, spriteCornerSource, spritePoseSource, spriteSource, unlitFragment, unlitVertex, VERTEX_UNIFORMS } from "./glsl.ts"
import { SKELETON_VERTEX_BYTES, SKELETON_VERTEX_LAYOUT } from "./skeleton-file.ts"
import type { AtlasShading, UnlitSourceOptions } from "./glsl.ts"
import { MESH_STRIP } from "./sprite-mesh.ts"

/** What a layer draws with once its material met its atlases and its
 * instance layouts: the pipeline, the per-vertex corner buffer every
 * instance reuses (the class's, shared by every layer of the class: the
 * unit quad, or a hull layer's mesh ring indices in strip order) and the
 * vertices one instance draws from it. */
export type SpritePipeline = { pipeline: RenderPipelineId; corners: BufferId; vertexCount: number }

export type Material = {
  /**
   * The pipeline this material draws a layer with, for the layer's
   * atlases (the fragment set is generated for them: one sampler per
   * atlas, the distance-field decodes) and its instance layouts (the
   * layer's own records, the material's instance buffers after them) -
   * lazily created, one program per atlas list and one pipeline per
   * layout list met. `hull` is a HULL layer's variant (an atlas with a
   * mesh): its vertex stage pulls the frame's mesh from the record
   * (spriteCornerSource), its fragment set discards outside the frame,
   * and its layouts carry the record's mesh field. The layers call it at
   * creation.
   */
  pipeline(atlases: readonly AtlasShading[], layouts: readonly VertexAttribute[][], label: string, hull?: boolean): SpritePipeline
  /**
   * The pipeline a skeleton (addSkeleton) draws its parts with on a layer
   * of these atlases: the class's skinned vertex stage (its `skinVertex`,
   * else the stock skinnedVertex forwarding the instance buffers'
   * attributes) under the same fragment stage, over the skeleton vertex
   * layout, the host's pose record and the sprite record of
   * `spriteFloats` floats (its tint and clamp read, its stride the
   * host's), then the material's instance buffers. Lazily created, one per
   * atlas list and record size met; addSkeleton calls it.
   */
  skinnedPipeline(atlases: readonly AtlasShading[], spriteFloats: number, label: string, hull?: boolean): RenderPipelineId
  /** The uniform values this material seeds on every target of its
   * layer (a view, a tile chunk); the layer's own params apply over them. */
  params: ShaderParams
  /** Sampler bindings beyond the atlases (a palette LUT, a noise
   * texture), bound on every target of the layer. They share the
   * device's sampler budget with the atlases (limits.maxTextureUnits). */
  textures?: TextureBindings
  /** How the layer's sprites blend into its targets: pipeline state,
   * fixed with the material. */
  blend: BlendMode
  /** The instance buffers the pipeline declares after the layer's own
   * (shaderMaterialClass's `instanceBuffers`): one per-sprite style
   * record stream each, app-owned, in any vertex format. */
  instanceBuffers?: VertexBufferLayout[]
  /** The style record a fresh sprite starts with (one value per
   * component of the FIRST instance buffer's attributes, in order);
   * absent = zeros. */
  instanceStyle?: ArrayLike<number>
  /** Layer pixels the vertex stage may draw beyond a sprite's rect on
   * any side (shaderMaterialClass's `cullMargin`): what a culling layer
   * grows every sprite's cull box by. Absent = 0, the stock stages draw
   * inside the rect. The box is also what a write re-renders, so a stage
   * drawing past it leaves stale pixels anywhere in the view. */
  cullMargin?: number
  /** True when the vertex stage (or the skinned stage) clamps by bounds of
   * its own: it calls spriteClampSide other than in the per-sprite clamp
   * `screenSizeScale(spriteClampSide(iScale), uCamera.z, iScreenPx)`
   * (read from the source by shaderMaterialClass, as 3d's
   * Material.clampSide is). A node layer then has the core stage every
   * sprite's clamp side (spatial.setScreenClamp with core's
   * UNREACHED_CEILING_PX), which a node layer's spriteClampSide reads.
   * Absent = false: the core stages the side only for a sprite with a
   * minScreenPx or a maxScreenPx, and another sprite's side reads 0, no
   * clamp, so a sprite without a clamp pays nothing for one. Record and
   * tile layers measure the side from the size and need none. */
  clampSide?: boolean
  /** Present on materials that own their pipeline (shaderMaterial). */
  dispose?(): void
}

export type ShaderMaterialClassOptions = {
  /**
   * Vertex stage GLSL. MUST declare and use `uniform vec4 uCamera`,
   * `uniform vec4 uCameraRot` and `uniform vec2 uViewport` (the view's
   * camera mapping, written per view) - a source mentioning any of them
   * not at all throws right here - and write the varyings the fragment
   * set reads (SPRITE_VARYINGS from `@solidrt/2d/glsl`, SPRITE_VERTEX_BODY
   * writes them). Declare any of the layer's record attributes by name
   * (iPos, iRot, iScale, iUv, iTint, iScreenPx, iAtlas, iOutline - the
   * same names on every layer kind) and your own instance buffers';
   * undeclared ones are skipped. `iAtlas` is the sampler index and the
   * outline's width in world pixels, `iOutline` its colour. The vertex
   * itself comes from
   * `spriteCorner(spriteQuadSize(size), zoom, outlinePx, iUv)`, which the
   * layer prepends (the quad's corner, or a hull layer's mesh point), and
   * MUST be placed with `spritePlace(unit) * size` (the sprite's anchor,
   * its frame's trim and its flips; a stage without a spritePlace call
   * throws right here); a stage never declares or reads the corner input
   * `aPos` (a throw right here either). The world directions the corner
   * runs along come from `spriteAxes(rot, axisX, axisY)`, which the layer
   * prepends too (spritePoseSource; on a node layer they carry the pose
   * record's skew, a per-axis group scale's shear): SPRITE_VERTEX_BODY
   * places along them, and a stage that maps the corner to the world by
   * hand calls it as well. SPRITE_VERTEX is the stock stage.
   */
  vertex: string
  /**
   * The vertex stage a skeleton's parts draw with (addSkeleton), under
   * the same fragment: default the stock skinnedVertex from
   * `@solidrt/2d/glsl`, forwarding the instance buffers' attributes as
   * unlitVertex does. The layer prepends the same pose and corner sources
   * (the corner source's `aPos` is the skeleton vertex position); see
   * skinnedVertex for the inputs and uniforms a skinned stage reads. The
   * material's sprite `vertex` stage does not run for a skeleton.
   */
  skinVertex?: string
  /**
   * Fragment stage GLSL over the layer's SET, which the layer prepends:
   * the varyings, the atlas samplers, `uTint`, the `Sprite` struct,
   * `spriteOf()` and `spriteSample(uv)` (spriteSource in `./glsl`) are
   * declared for you - declare none of them. Start main with `Sprite s
   * = spriteOf();` (the derivatives every tap uses are taken there);
   * `unlitFragment(options)` is the stock one.
   */
  fragment: string
  /**
   * Instance buffers: one layout per per-sprite buffer (`{ attributes
   * }`: any vertex format, tightly packed in list order; stepMode is
   * "instance" by definition here), bound after the layer's own records.
   * The vertex stage reads the attributes as `in` variables beside the
   * record's, and each drawn sprite gets one record from each buffer:
   * the material's STYLE record(s), written with setInstanceStyle (the
   * first buffer), instanceAttribute + updateRecords (any), or
   * records(layer, stream) in bulk. A palette index is a `uint8x4` at
   * four bytes, a dissolve amount a `float16x2`. Names may not reuse the
   * layer's own (LAYER_ATTRIBUTE_NAMES).
   */
  instanceBuffers?: VertexBufferLayout[]
  /** The style record a fresh sprite starts with (one value per
   * component of the first instance buffer's attributes, in order);
   * default zeros. The identity of whatever the stage does with the
   * record - white for a multiplied tint. */
  instanceStyle?: ArrayLike<number>
  /**
   * How the sprites blend into the layer's targets, core gpu's
   * BlendMode; default "alpha" (premultiplied source-over in draw order,
   * the fragment writing premultiplied output). "add" for glows,
   * explosions and additive particles, "multiply" to darken, "none" to
   * overwrite.
   */
  blend?: BlendMode
  /**
   * Layer pixels the vertex stage moves geometry beyond the sprite's rect,
   * at most, on any side: a sway, a wobble, a stage that pads the quad. A
   * culling layer (SpriteLayerOptions.cull) grows every sprite's cull box
   * by it, so a sprite whose box is just off screen but whose drawn
   * geometry reaches in still draws (Godot's `extra_cull_margin`). The
   * grown box is also what a write to the sprite re-renders, so geometry
   * drawn past it leaves stale pixels anywhere in the view, not only at
   * its edge. A finite, non-negative number; default 0. A stage that
   * moves geometry by an unbounded amount wants `cull: false` on its
   * layer instead.
   */
  cullMargin?: number
  label?: string
}

/** The instance half of a shader material: uniform seeds and sampler
 * bindings for one parameterisation of a class's program. */
export type ShaderMaterialInstanceOptions = {
  /** Uniform seeds beyond the standard set (a prelude's uniforms);
   * update per layer later with setLayerParams. */
  params?: ShaderParams
  /** Sampler bindings beyond the atlases; names may not be an atlas
   * sampler's (uAtlasN). */
  textures?: TextureBindings
}

export type ShaderMaterialOptions = ShaderMaterialClassOptions & ShaderMaterialInstanceOptions

/**
 * One program and pipeline, many parameterisations: the class/instance
 * split unlit has internally, for your own GLSL. `instance()` returns a
 * Material sharing the class's pipelines with its own params/textures -
 * the class compiles once per atlas list met, and dispose() is on the
 * class alone (instances hold nothing of their own).
 */
export type ShaderMaterialClass = {
  instance(opts?: ShaderMaterialInstanceOptions): Material
  /** Destroy the shared programs, pipelines and quad. Layers still
   * drawing with an instance draw nothing valid afterwards. */
  dispose(): void
}

// The atlas sampler names a material texture may not take.
const ATLAS_UNIFORM = /^uAtlas\d+$/

// The per-sprite clamp, as the stock stages write it: the clamp side by
// the sprite's own bounds (iScreenPx). A stage's spriteClampSide call
// anywhere else clamps by bounds of its own (Material.clampSide).
const SPRITE_CLAMP_CALL = /screenSizeScale\s*\(\s*spriteClampSide\s*\(\s*iScale\s*\)\s*,\s*uCamera\.z\s*,\s*iScreenPx\s*\)/g
const CLAMP_SIDE_CALL = /\bspriteClampSide\s*\(/

/** Whether a vertex stage clamps by bounds of its own: a spriteClampSide
 * call outside the per-sprite clamp. A comment that names it counts too,
 * which only costs the side's staging, never a wrong picture. */
function clampsOnItsOwn(stage: string): boolean {
  return CLAMP_SIDE_CALL.test(stage.replace(SPRITE_CLAMP_CALL, ""))
}

/** The key of an atlas list for the program cache: the shading of each
 * atlas in order (a colour atlas, or a field with its range), which is
 * exactly what spriteSource varies on. */
function atlasKey(atlases: readonly AtlasShading[]): string {
  return atlases.map(a => (a.sdf === undefined ? "rgb" : "sdf" + a.sdf.range)).join(",")
}

/** The texture bindings' validation, shared by the instance forms:
 * a name an atlas sampler takes is a throw. */
function checkTextures(site: string, textures: TextureBindings | undefined): void {
  if (textures === undefined) return
  for (let name of Object.keys(textures)) {
    if (ATLAS_UNIFORM.test(name)) throw new Error(`${site}: texture '${name}' is an atlas sampler's name; the layer binds those itself`)
  }
}

/**
 * A material class from your own GLSL: the standard pipeline header
 * (`fragColor`, `iResolution`) is always prepended, so a 2d material
 * source has no `#version` line; the fragment sits behind the layer's
 * generated set. Two calls with identical
 * sources compile two programs - there is no dedupe by source value (a
 * hidden cache keyed by content is the anti-pattern the GPU layer avoids
 * throughout); the class IS the app-owned split. Create one per program
 * at app scope, `instance()` per look, and `dispose()` the class when
 * the app is done with the look for good.
 */
export function shaderMaterialClass(opts: ShaderMaterialClassOptions): ShaderMaterialClass {
  // The camera contract, checked where the mistake is made: a vertex
  // stage that never mentions the mapping uniforms cannot place sprites,
  // and with shared params skipping undeclared names the omission would
  // otherwise surface as a blank view, not an error.
  for (let name of VERTEX_UNIFORMS) {
    if (!new RegExp("\\b" + name + "\\b").test(opts.vertex)) {
      throw new Error(`shaderMaterial vertex stage must declare and use '${name}' (the camera mapping; see SPRITE_VARYINGS in @solidrt/2d/glsl)`)
    }
  }
  // The corner input is the layer's (a hull layer has no aPos at all), so
  // a stage reading it would compile on quad layers only.
  if (/\baPos\b/.test(opts.vertex)) {
    throw new Error("shaderMaterial vertex stage must not declare or read 'aPos': the layer prepends the corner; place the vertex with spriteCorner(size, zoom, outlinePx, iUv) (see SPRITE_VERTEX_BODY in @solidrt/2d/glsl)")
  }
  // The anchor, the trim and the flips reach the vertex through
  // spritePlace alone: a stage without it would draw an anchored or
  // trimmed sprite centered and whole, with no error.
  if (!/\bspritePlace\s*\(/.test(opts.vertex)) {
    throw new Error(
      "shaderMaterial vertex stage must place its corner with spritePlace: " +
        "corner = spritePlace(spriteCorner(spriteQuadSize(size), zoom, outlinePx, iUv)) * size " +
        "(the anchor, the frame's trim and the flips; see unlitVertex in @solidrt/2d/glsl)",
    )
  }
  let cullMargin = opts.cullMargin ?? 0
  if (!(Number.isFinite(cullMargin) && cullMargin >= 0)) {
    throw new Error(`shaderMaterial cullMargin must be a finite non-negative number of layer pixels, got ${opts.cullMargin}`)
  }
  // Records are tightly packed like the layer's own; explicit strides and
  // offsets are the engine's, reachable through core's own pipeline API.
  // An unknown format would otherwise make a NaN stride at the layer.
  for (let layout of opts.instanceBuffers ?? []) {
    if (layout.stepMode === "vertex") throw new Error("shaderMaterial instanceBuffers are instance-step by definition; drop stepMode")
    if (layout.arrayStride !== undefined || layout.attributes.some(a => a.offset !== undefined)) {
      throw new Error("shaderMaterial instanceBuffers are tightly packed records; drop arrayStride and offset")
    }
    checkLayout(layout.attributes, "shaderMaterial instanceBuffers")
    for (let attr of layout.attributes) {
      if (LAYER_ATTRIBUTE_NAMES.includes(attr.name)) throw new Error(`shaderMaterial instance attribute '${attr.name}' is one of the layer's own record attributes; pick another name`)
    }
  }
  // An empty list declares nothing - same as absent.
  let instanceBuffers = opts.instanceBuffers?.length ? opts.instanceBuffers.map(b => ({ stepMode: "instance" as const, attributes: b.attributes.map(a => ({ ...a })) })) : undefined
  if (opts.instanceStyle !== undefined) {
    if (instanceBuffers === undefined) throw new Error("shaderMaterial instanceStyle needs an instance buffer to describe")
    // Encoded once here so a wrong length throws at creation, not at the
    // first addSprite.
    encodeRecord(instanceBuffers[0]!.attributes, opts.instanceStyle, "shaderMaterial instanceStyle")
  }
  let blend = opts.blend ?? "alpha"
  let clampSide = clampsOnItsOwn(opts.vertex) || (opts.skinVertex !== undefined && clampsOnItsOwn(opts.skinVertex))
  let label = opts.label ?? "shader-material"
  let quad: BufferId | undefined
  let ring: BufferId | undefined
  let programs = new Map<string, ProgramId>()
  let pipelines = new Map<string, RenderPipelineId>()
  let cornersFor = (hull: boolean): BufferId => {
    // One corner buffer per variant, reused by every instance of every
    // layer of the class: the unit quad (triangle strip), or the mesh
    // ring's indices in strip order.
    if (hull) {
      if (ring === undefined) ring = createBuffer(new Float32Array(MESH_STRIP), { label: `${label}-ring`, autoFree: false })
      return ring
    }
    if (quad === undefined) quad = createBuffer(new Float32Array([-0.5, -0.5, 0.5, -0.5, -0.5, 0.5, 0.5, 0.5]), { label: `${label}-quad`, autoFree: false })
    return quad
  }
  // The hull variant's key: its push also varies on the mip chains.
  let hullKey = (atlases: readonly AtlasShading[], hull: boolean): string => (hull ? (atlases.some(a => a.mipmap === true) ? "|hull-mip" : "|hull") : "")
  // A layer whose records carry the box (the node layer's `iBox`,
  // SPRITE_ATTRIBUTES) gets the placing variant of the corner source,
  // which reads it; the record and tile layers the identity one.
  let placedBy = (layouts: readonly VertexAttribute[][]): boolean => layouts.some(l => l.some(a => a.name === "iBox"))
  // A layer whose pose record carries the skew and the clamp side (the
  // node layer's `iSkewSide`, POSE_ATTRIBUTES) gets the pose source that
  // reads them; the record and tile layers the right-angle axes and the
  // smaller side of the size.
  let skewedBy = (layouts: readonly VertexAttribute[][]): boolean => layouts.some(l => l.some(a => a.name === "iSkewSide"))
  let programFor = (atlases: readonly AtlasShading[], hull: boolean, placed: boolean, skewed: boolean): ProgramId => {
    let key = atlasKey(atlases) + hullKey(atlases, hull) + (placed ? "|placed" : "") + (skewed ? "|skewed" : "")
    let program = programs.get(key)
    if (program === undefined) {
      let vs = compileShader("vertex", spritePoseSource(skewed) + spriteCornerSource(atlases, hull, placed) + opts.vertex, { header: true })
      let fs = compileShader("fragment", spriteSource(atlases, hull, blend === "alpha") + opts.fragment, { header: true })
      program = linkProgram(vs, fs, { label })
      destroyShader(vs)
      destroyShader(fs)
      programs.set(key, program)
    }
    return program
  }
  // The skinned stage's programs and pipelines, keyed like the sprite
  // stage's: the atlas list, the fragment's hull variant and (pipelines)
  // the sprite record's size.
  let skinPrograms = new Map<string, ProgramId>()
  let skinPipelines = new Map<string, RenderPipelineId>()
  let skinnedFor = (atlases: readonly AtlasShading[], spriteFloats: number, layerLabel: string, hull = false): RenderPipelineId => {
    let key = atlasKey(atlases) + hullKey(atlases, hull) + "|" + spriteFloats
    let pipeline = skinPipelines.get(key)
    if (pipeline !== undefined) return pipeline
    let programKey = atlasKey(atlases) + hullKey(atlases, hull)
    let program = skinPrograms.get(programKey)
    if (program === undefined) {
      let stage = opts.skinVertex ?? skinnedVertex(instanceBuffers?.flatMap(b => b.attributes) ?? [])
      let vs = compileShader("vertex", spritePoseSource(true) + spriteCornerSource(atlases, false, false) + stage, { header: true })
      let fs = compileShader("fragment", spriteSource(atlases, hull, blend === "alpha") + opts.fragment, { header: true })
      program = linkProgram(vs, fs, { label: `${label}-skinned` })
      destroyShader(vs)
      destroyShader(fs)
      skinPrograms.set(programKey, program)
    }
    pipeline = createRenderPipeline(program, {
      label: `${label}-${layerLabel}-skinned`,
      topology: "triangles",
      buffers: [
        { stepMode: "vertex", arrayStride: SKELETON_VERTEX_BYTES, attributes: SKELETON_VERTEX_LAYOUT.map(a => ({ ...a })) },
        { stepMode: "instance", attributes: POSE_ATTRIBUTES },
        { stepMode: "instance", arrayStride: spriteFloats * Float32Array.BYTES_PER_ELEMENT, attributes: SKINNED_SPRITE_ATTRIBUTES },
        ...(instanceBuffers ?? []),
      ],
      blend,
    })
    skinPipelines.set(key, pipeline)
    return pipeline
  }
  let pipelineFor = (atlases: readonly AtlasShading[], layouts: readonly VertexAttribute[][], layerLabel: string, hull = false): SpritePipeline => {
    let key = atlasKey(atlases) + hullKey(atlases, hull) + "|" + layouts.map(l => layoutKey(l)).join("|")
    let pipeline = pipelines.get(key)
    if (pipeline === undefined) {
      let corner: VertexAttribute = hull ? { name: "aCorner", format: "float32" } : { name: "aPos", format: "float32x2" }
      pipeline = createRenderPipeline(programFor(atlases, hull, placedBy(layouts), skewedBy(layouts)), {
        label: `${label}-${layerLabel}`,
        topology: "triangle-strip",
        buffers: [{ attributes: [corner] }, ...layouts.map(attributes => ({ stepMode: "instance" as const, attributes })), ...(instanceBuffers ?? [])],
        blend,
      })
      pipelines.set(key, pipeline)
    }
    return { pipeline, corners: cornersFor(hull), vertexCount: hull ? MESH_STRIP.length : 4 }
  }
  return {
    instance(inst = {}) {
      checkTextures("shaderMaterial instance", inst.textures)
      return {
        pipeline: pipelineFor,
        skinnedPipeline: skinnedFor,
        params: inst.params ?? {},
        textures: inst.textures,
        blend,
        instanceBuffers,
        instanceStyle: opts.instanceStyle,
        cullMargin,
        ...(clampSide && { clampSide }),
      }
    },
    dispose() {
      for (let pipeline of pipelines.values()) destroyRenderPipeline(pipeline)
      pipelines.clear()
      for (let program of programs.values()) destroyProgram(program)
      programs.clear()
      for (let pipeline of skinPipelines.values()) destroyRenderPipeline(pipeline)
      skinPipelines.clear()
      for (let program of skinPrograms.values()) destroyProgram(program)
      skinPrograms.clear()
      if (quad !== undefined) {
        destroyBuffer(quad)
        quad = undefined
      }
      if (ring !== undefined) {
        destroyBuffer(ring)
        ring = undefined
      }
    },
  }
}

/**
 * A material from your own GLSL: the custom-look escape hatch, first-class
 * next to unlit. A class with a single instance - `shaderMaterialClass()`
 * is the form for one program with many parameterisations. The INSTANCE
 * is the pipeline handle: two calls with identical sources compile two
 * programs. Create one per look at app scope, share it across layers,
 * and `dispose()` it if the app is done with the look for good.
 */
export function shaderMaterial(opts: ShaderMaterialOptions): Material {
  let cls = shaderMaterialClass(opts)
  let material = cls.instance(opts)
  material.dispose = cls.dispose
  return material
}

export type UnlitOptions = Omit<UnlitSourceOptions, "forwards"> & {
  /** See ShaderMaterialClassOptions.blend; default "alpha". */
  blend?: BlendMode
  /** Uniform seeds for the prelude's uniforms (the layer's params apply
   * over them; update later with `layer.setParams`). */
  params?: ShaderParams
  /** Sampler bindings the prelude declares (a palette LUT, a noise
   * texture), beyond the atlases. */
  textures?: TextureBindings
  /**
   * Per-sprite style record(s) the surface reads, see
   * ShaderMaterialClassOptions.instanceBuffers. The stock vertex stage
   * forwards every attribute unchanged as a flat varying - `iPalette`
   * reaches the prelude and the surface as `vPalette` (forwardedName),
   * so the names follow the layer's own `i` + capital convention - and
   * the app writes the records with setInstanceStyle, instanceAttribute
   * or records(layer, stream). A palette index per sprite, a flash
   * amount, a dissolve threshold: the data a look varies on.
   */
  instanceBuffers?: VertexBufferLayout[]
  /** See ShaderMaterialClassOptions.instanceStyle. */
  instanceStyle?: ArrayLike<number>
  label?: string
}

// One shaderMaterialClass per unlit option combination (blend x prelude x
// surface x instance layouts), cached for the app's lifetime like 3d's;
// one program per atlas list and one pipeline per layout list inside
// each.
let unlitClasses = new Map<string, ShaderMaterialClass>()

/**
 * The stock material, the one every layer draws with unless told
 * otherwise: the atlas texel times the sprite's tint (a distance-field
 * atlas decoded to its fill and outline), times the layer tint, blended
 * with `blend`. `prelude`/`surface` is the tier-2 slot: `void
 * surface(inout Sprite s)` called with the struct filled and before the
 * layer tint - a palette lookup, a hit flash, a dissolve, a scrolling
 * `spriteSample` - with the prelude's uniforms as layer params and the
 * `instanceBuffers` records as flat varyings. One program per distinct
 * source, keyed like every option; the name says the shading model,
 * Unity's Sprite-Unlit, which a 2d `lit` would differ on.
 */
export function unlit(opts: UnlitOptions = {}): Material {
  let blend = opts.blend ?? "alpha"
  let prelude = opts.prelude ?? ""
  let surface = opts.surface ?? ""
  let instanceBuffers = opts.instanceBuffers?.length ? opts.instanceBuffers : undefined
  let forwards = instanceBuffers?.flatMap(b => b.attributes) ?? []
  for (let attr of forwards) forwardedName(attr.name)
  let key = [blend, prelude, surface, forwards.map(a => a.name + ":" + a.format).join(","), opts.instanceStyle === undefined ? "" : Array.from(opts.instanceStyle).join(" ")].join("|")
  let cls = unlitClasses.get(key)
  if (cls === undefined) {
    cls = shaderMaterialClass({
      vertex: unlitVertex(forwards),
      fragment: unlitFragment({ prelude, surface, forwards }),
      instanceBuffers,
      instanceStyle: opts.instanceStyle,
      blend,
      label: opts.label ?? "unlit",
    })
    unlitClasses.set(key, cls)
  }
  return cls.instance({ params: opts.params, textures: opts.textures })
}

/** The sampler count a material binds beyond the atlases: what
 * checkAtlases subtracts from the device's budget. Internal. */
export function materialSamplers(material: Material): number {
  return material.textures === undefined ? 0 : Object.keys(material.textures).length
}

/** The style record a fresh sprite of `material` starts with in its
 * instance buffer `i`: the material's instanceStyle encoded for the
 * first buffer, zeros for every other. Internal - the layers copy it
 * into every new slot. */
export function materialBlank(material: Material, i: number): Uint8Array {
  let layout = material.instanceBuffers![i]!.attributes
  let values = i === 0 && material.instanceStyle !== undefined ? material.instanceStyle : new Array<number>(layoutComponents(layout)).fill(0)
  return encodeRecord(layout, values, "instanceStyle")
}
