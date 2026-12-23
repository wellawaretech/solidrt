// Materials pair GLSL with pipeline state, deduped hard: one program per
// material CLASS (unlit color, unlit textured), and one render pipeline
// per vertex layout the class meets (a pipeline is program + attribute
// list, so the program never recompiles for a wider geometry),
// created lazily at first use and kept for the app's lifetime. A material
// INSTANCE is just the per-entry uniform values (and sampler bindings) it
// contributes when a mesh becomes a draw entry - so a thousand meshes with
// a thousand colors still share one pipeline.
//
// Colors are straight [r, g, b, a?] 0..1 at the API and premultiplied here
// once, at the boundary (the engine's pixel contract). An alpha below 1
// blends only on a `transparent: true` material (Three's rule: the flag is
// explicit, alpha alone still draws opaque). Transparent materials build
// their pipeline with blend "alpha" and depthWrite off, and the scene draws
// their meshes after the opaque ones, sorted back-to-front per mesh.
//
// Custom looks get the same split through shaderMaterialClass (one
// program, instance() per parameterisation); shaderMaterial is a class with
// a single instance. The raw layer (compileShader / createRenderPipeline in
// @solidrt/core/gpu) stays first-class beneath both.

import {
  checkScreenSize,
  compileFragmentProgram,
  compileShader,
  createRenderPipeline,
  destroyProgram,
  destroyRenderPipeline,
  destroyShader,
  glsl,
  linkProgram,
  programAttributes,
  SCREEN_SIZE_GLSL,
} from "@solidrt/core/gpu"
import type {
  BlendMode,
  CullMode,
  ProgramId,
  VertexBufferLayout,
  RenderPipelineId,
  ShaderParams,
  TextureBindings,
  TextureId,
  Topology,
  VertexAttribute,
} from "@solidrt/core/gpu"
import { formatFeeds, geometryKey, geometryLayouts, geometrySlot, VERTEX_FORMATS } from "./geometry.ts"
import type { Geometry } from "./geometry.ts"
import type { VertexLayout } from "./geometry.ts"
import { linearColor, premultipliedColor } from "./color.ts"
import {
  INSTANCE_COLOR_ATTRIBUTES,
  INSTANCE_MATRIX,
  INSTANCE_MATRIX_ATTRIBUTES,
  phongFragment,
  litShadowFragment,
  litVertex,
  BLEND_SPACE,
  standardFragment,
  SURFACE_DEFAULTS,
  UNLIT_VERTEX,
  unlitFragment,
  unlitShadowFragment,
  unlitVertex,
  resolveFragment,
  MORPH_APPLY_POSITION,
  MORPH_DECLS,
} from "./glsl.ts"
import { SKIN_DECLS, SKIN_MATRIX } from "@solidrt/core/shaders"

export type Material = {
  /** The pipeline this material draws with for geometry of `layout` and
   * `topology` (lazily created, one per pair met): the geometry says what
   * its indices are, the material draws them that way. */
  pipeline(geometry: Geometry, topology: Topology): RenderPipelineId
  /** Per-entry uniform values this material contributes at addDraw. */
  params: ShaderParams
  /** Per-entry sampler bindings, when the material samples textures. */
  textures?: TextureBindings
  /** True when the vertex stage declares `uNormal`: the scene then writes
   * the world matrix's inverse-transpose alongside uModel for meshes using
   * this material (set automatically by shaderMaterial). */
  normalMatrix?: boolean
  /** True when the vertex stage declares `uClampSide` (read from the
   * source, like normalMatrix): the scene then has the core write the
   * mesh's clamp side there with its uModel while the mesh clamps
   * (`spatial.clampSide`: its own smaller side times the most its frame
   * stretches it, what a sprite's screen-size clamp measures). A mesh
   * under such a material that is not the stock sprite() stage always
   * clamps: its stage clamps by bounds of its own, which the scene does
   * not know. A stock sprite clamps while its uScreenPx holds a floor or
   * a ceiling; an unclamped one's entry gets no write and uploads no extra
   * param per draw, and its uniform keeps whatever side its program last
   * held, which the clamp ignores with both bounds off. */
  clampSide?: boolean
  /** The vertex attributes the linked program reads from the geometry
   * (name and format, per the engine's reflection of the compiled program,
   * instance attributes excluded). Links the program on first call. A mesh
   * whose geometry layout lacks any of them is rejected at add(); extra
   * channels in the geometry are fine (inactive attributes keep the
   * stride). */
  attributes(): VertexAttribute[]
  /** True when the pipeline blends over (its `blend`, "alpha" by default,
   * with depthWrite off): the scene draws this material's meshes after
   * every opaque and cutout one, sorted back-to-front by the center of
   * their world bounds and re-sorted as the camera moves. */
  transparent?: boolean
  /** True when the fragment discards (a stock material's `alphaTest`, a
   * shaderMaterialClass told `cutout`): the scene draws this material's
   * meshes in the cutout queue, after the solid opaques and front-to-back
   * like them, so the solids fill the depth before the fragments that
   * cannot early-z. */
  cutout?: boolean
  /** How a `sprite()` material's quad faces the camera (set by sprite()):
   * what the scene's pick rebuilds to test a sprite against the quad it
   * draws. Absent on every other material. */
  billboard?: "full" | "fixed-y"
  /** The instance buffers, when the material's pipeline declares them
   * (shaderMaterialClass's `instanceBuffers`; the stock materials'
   * `instanced`), one layout per buffer after the geometry's. Such a
   * material draws populated meshes only - an instanced mesh binds the
   * first to the core-written matrix records and the second to its
   * app-written style records, a record mesh binds the first to its
   * records - and createMesh meshes are rejected at add(). */
  instanceBuffers?: VertexBufferLayout[]
  /** The style record (one value per component of the second instance
   * buffer's attributes, in order) every fresh instance of an instanced
   * mesh starts with; absent = zeros. White for the stock materials'
   * `instanceColors`. */
  instanceStyle?: ArrayLike<number>
  /** What a shadow view draws this material's meshes with instead of its
   * default depth override: the depth pass culling the side this material
   * culls (Three's shadowSide rule, Godot's shadow pass), so a `cull:
   * "none"` caster casts from both faces, for a cutout (lit
   * alphaTest with a map) the same discard, so a plant casts leaves and
   * not rectangles, for a skinned material the same skinning, so a
   * posed caster casts its pose, and for an instanced class with
   * `shadowVertex` the same instance placement, so a fleet casts where
   * its records stand. Absent = the default (a back-culling material
   * casts from its back faces); an instanced material without one is
   * SKIPPED by shadow views. A shaderMaterial supplies its own through
   * the instance option of the same name. */
  shadow?: Material
  /** True when the vertex stage declares `uBones` (read from the source,
   * like normalMatrix): the program skins by the mesh's palette texture,
   * so a shadow or override entry for a skinned mesh merges the mesh's
   * own uBones binding even though this material is not the mesh's. */
  skinned?: boolean
  /** True when the vertex stage declares `uMorphs` (read from the source,
   * like skinned): the program morphs by the geometry's packed targets
   * and the mesh's weights row, so a shadow or override entry for a
   * morphed mesh merges the mesh's morph bindings and params even though
   * this material is not the mesh's. */
  morphed?: boolean
  /** True when the fragment stage declares `uLodFade` (read from the
   * source, like normalMatrix): the scene then writes the LOD cross-fade
   * band to entries drawn with this material (every stock material; a
   * custom class composes LOD_FADE from `@solidrt/3d/glsl`). Without it
   * an entry under a fading LOD level switches hard at the band's
   * midpoint. */
  lodFade?: boolean
  /** True when a stage declares `uLayers` (read from the source, like
   * lodFade; every lit source composing LIGHT_LOOKUP does): the scene
   * then seeds and follows the mesh's `layers` bitmask on entries drawn
   * with this material, which is what lightVector masks lights against.
   * Like the other declared-uniform flags, a source that declares
   * uLayers without using it is rejected at add(). */
  layered?: boolean
  /** True when the fragment declares `uEnv` (read from the source, like
   * layered; every source composing ENVIRONMENT does - `standard`
   * always, `phong` with `reflectivity`): the scene then applies a
   * mesh's own `environment` to entries drawn with this material. On a
   * material without it the mesh's environment is a no-op, never an
   * error - "no reflection" is already true. */
  env?: boolean
  /** Present on materials that own their pipeline (shaderMaterial). */
  dispose?(): void
}

// One shaderMaterialClass per unlit option combination (map x transparent
// x cull x alphaTest), cached for the app's lifetime like phong's; one
// pipeline per vertex layout inside each.
let unlitClasses = new Map<string, ShaderMaterialClass>()

export type UnlitOptions = {
  /** Straight [r, g, b] or [r, g, b, a], 0..1, sRGB - a color picker's
   * values. The library decodes it to linear light for shading and the
   * output stage encodes the result back (see the color contract in
   * agents/materials.md); an unlit surface with no tone mapping
   * shows the value as given. Default white. */
  color?: [number, number, number] | [number, number, number, number]
  /** A texture id to sample (tinted by `color` when both are given).
   * Create a color image with `format: "rgba8-srgb"` so it decodes to
   * linear light like `color`; a plain rgba8 map reads as linear data and
   * shows washed out. */
  map?: TextureId
  /** Multiply the base by the geometry's per-vertex aColor - the "colored"
   * layout: withColors geometry, a gridHelper or axesHelper (add() throws
   * without the channel). Three's vertexColors, Godot's
   * vertex_color_use_as_albedo. */
  vertexColors?: boolean
  /** Blend over what is behind (color alpha and map alpha both count).
   * Without it an alpha below 1 still draws opaque. See Material.transparent.
   * Implied by any `blend` but "none". */
  transparent?: boolean
  /** The blend factors of a transparent draw, "alpha" when absent
   * (Three's blending, Godot's blend_mode): "add" for glows and additive
   * particles, "multiply" to darken. Any mode but "none" makes the
   * material transparent - drawn after the opaques, depthWrite off -
   * unless `transparent: false` says otherwise, the shaderMaterial rule. */
  blend?: BlendMode
  /** Which faces to drop; default "back". "none" draws both sides of
   * single-layer geometry (foliage cards, glass, a mirrored part), and
   * lit materials then light a back face with its normal flipped, as
   * Three's DoubleSide and Godot's CULL_DISABLED do. */
  cull?: CullMode
  /** Cutout: drop a fragment whose final alpha (color x map, and the
   * vertex color under vertexColors) is below this, 0..1 (Three's alphaTest, glTF
   * alphaMode MASK with its alphaCutoff). Opaque otherwise: depth-written
   * and drawn after the solid opaques (Material.cutout), never blended
   * like `transparent`. Foliage cards and fences want it with `cull:
   * "none"`; a mapped cutout casts its cutout (Material.shadow). */
  alphaTest?: number
  /** Take the scene's fog (default true, Three's `material.fog`): the
   * fragment fades toward the fog color with its distance from the
   * camera once `scene.setFog` is set. `false` drops the fog code from
   * the program - a sky sphere or a far backdrop that must keep its
   * color, an emissive marker. */
  fog?: boolean
  /** Offset and repeat for the uv every map of this material samples:
   * `uv * repeat + offset` (defaults `[1, 1]` / `[0, 0]`). ONE transform
   * per MATERIAL (Godot's uv1_offset/uv1_scale, Unity's Tiling/Offset) -
   * deliberately not Three's per-texture transform, since a TextureId is
   * a shared value whose sampling is creation-time state. A cutout's
   * shadow transforms the same way; lit's lightMap (aUV2) is exempt.
   * Scrolling surfaces (water, a conveyor) drive it per frame with
   * `setMeshParams(mesh, { uMapTransform: [ru, rv, ou, ov] })`. Needs a
   * map; not with triplanar (whose repeat is uTriplanar). */
  mapTransform?: { offset?: [number, number]; repeat?: [number, number] }
  /** Skin positions (and lit normals) by the "skinned" layout's aJoints/
   * aWeights against the `uBones` palette texture - the rigged-model
   * variant createModel picks for skinned parts. The material then
   * requires "skinned" geometry, and something must bind `uBones`
   * (createModel binds each skin's palette texture to its meshes and
   * the spatial flush writes it from the joints). The shadow variants
   * (depth and cutout) skin the same way, so a caster casts its pose. */
  skinned?: boolean
  /** Displace positions (and lit normals) by the geometry's morph targets
   * (`geometry.morphs` - a glTF's blend shapes, or withMorphTargets)
   * weighted by the mesh's morph owner (setMorphWeights, a clip's weights
   * track): the vertex stage walks each vertex's packed entries before
   * any skinning. The material then requires geometry carrying targets
   * (a mesh without is rejected at add()); the shadow variants morph the
   * same way, so a caster casts its shape. Picking and the transparent
   * sort see the base shape, like skinning. */
  morph?: boolean
  /** Draw instanced meshes (createInstancedMesh / `<InstancedMesh>`):
   * the vertex stage places each copy by its instance matrix under the
   * mesh's uModel, and the material declares INSTANCE_MATRIX_ATTRIBUTES,
   * so it draws populated meshes ONLY (a createMesh mesh is rejected at
   * add()). The shadow variants place the same way, so a fleet casts.
   * Unity's per-material "Enable GPU Instancing"; Three's built-ins do
   * it implicitly on an InstancedMesh. */
  instanced?: boolean
  /** Multiply the base by a per-instance color (implies `instanced`):
   * the instance's style record is one premultiplied linear [r, g, b, a]
   * (INSTANCE_COLOR_ATTRIBUTES), starting white, written with
   * setInstanceStyle or `<Instance style>`. Three's setColorAt, Godot's
   * MultiMesh instance color. A cutout's shadow multiplies by the same
   * color, so alpha below `alphaTest` cuts the shadow with the pixels. */
  instanceColors?: boolean
  /** GLSL at file scope for `surface`: uniforms (each an ordinary
   * per-entry param, `params` on the mesh or setMeshParams) and helper
   * functions. See the tier-2 look in agents/shaders.md "Custom looks". */
  prelude?: string
  /** GLSL declaring `void surface(inout Surface s)`, called once the
   * program has resolved the base (the color, the map, the vertex and
   * instance colors, the cutout) and before the scene tail: rewrite
   * `s.base` or `discard`. The unlit program shades nothing, so `base`
   * is the only field read back and `s.normal` is zero. Runs in the
   * shadow twin too (attached whenever a surface is given), so what it
   * discards casts no shadow, the twin seeing a `prelude` uniform at its
   * zero value. One program per distinct source, like every option. */
  surface?: string
}

// The fog an unlit program composes: none when opted out, the additive
// form (fading toward black, see FOG) for an additive blend, else the
// scene's fog.
function fogForm(fog: boolean | undefined, blend: BlendMode | undefined): boolean | "additive" {
  if (fog === false) return false
  return blend === "add" ? "additive" : true
}

// The instance buffers a stock instanced material declares: the matrix
// record always, the color record beside it under instanceColors.
function stockInstanceBuffers(instanced: boolean, instanceColors: boolean): VertexBufferLayout[] | undefined {
  if (!instanced) return undefined
  let matrix = { attributes: INSTANCE_MATRIX_ATTRIBUTES }
  return instanceColors ? [matrix, { attributes: INSTANCE_COLOR_ATTRIBUTES }] : [matrix]
}
// A fresh instance's color: white, the multiplicative identity, so an
// instance never written shows the material's own color (Godot's default;
// Three's zero-filled instanceColor is the trap avoided here).
const INSTANCE_COLOR_DEFAULT = [1, 1, 1, 1]

/** The uMapTransform vec4 for a mapTransform option: [repeatU, repeatV,
 * offsetU, offsetV]. */
function mapTransformParam(t: { offset?: [number, number]; repeat?: [number, number] }): number[] {
  let repeat = t.repeat ?? [1, 1]
  let offset = t.offset ?? [0, 0]
  return [repeat[0], repeat[1], offset[0], offset[1]]
}

/**
 * An unlit material: flat color, textured when `map` is given; lines,
 * the debug helpers and additive glows (`blend: "add"`) all draw with
 * it.
 */
export function unlit(opts: UnlitOptions = {}): Material {
  let uColor = premultipliedColor(opts.color ?? [1, 1, 1])
  let map = opts.map !== undefined
  let blend = opts.blend
  let transparent = opts.transparent ?? (blend !== undefined && blend !== "none")
  let cull = opts.cull ?? "back"
  let alphaTest = opts.alphaTest !== undefined
  let fog = fogForm(opts.fog, blend)
  let mapTransform = opts.mapTransform !== undefined
  let skinned = opts.skinned === true
  let morph = opts.morph === true
  let instanceColors = opts.instanceColors === true
  let instanced = opts.instanced === true || instanceColors
  let vertexColors = opts.vertexColors === true
  let prelude = opts.prelude ?? ""
  let surface = opts.surface ?? ""
  if (mapTransform && !map) throw new Error("unlit: mapTransform without a map to transform")
  let key = [map, vertexColors, transparent, blend, cull, alphaTest, fog, mapTransform, skinned, instanced, instanceColors, morph, prelude, surface].join("|")
  let cls = unlitClasses.get(key)
  if (cls === undefined) {
    cls = shaderMaterialClass({
      vertex: unlitVertex({ vertexColors, skinned, instanced, instanceColors, morph }),
      fragment: unlitFragment({ map, vertexColors, alphaTest, transparent, fog, mapTransform, instanceColors, prelude, surface }),
      shadowVertex: instanced ? shadowDepthVertex(skinned, true, morph) : undefined,
      instanceBuffers: stockInstanceBuffers(instanced, instanceColors),
      instanceStyle: instanceColors ? INSTANCE_COLOR_DEFAULT : undefined,
      transparent,
      cutout: alphaTest,
      blend,
      cull,
      label: "scene-unlit-" + key,
    })
    unlitClasses.set(key, cls)
  }
  let params: ShaderParams = { uColor }
  if (alphaTest) params.uAlphaTest = opts.alphaTest!
  if (mapTransform) params.uMapTransform = mapTransformParam(opts.mapTransform!)
  // A mapped cutout casts its cutout and a surface function casts its
  // discards (lit's rule); a color-only alphaTest is all or nothing and
  // keeps the plain depth variant.
  return cls.instance({
    params,
    textures: map ? { uMap: opts.map! } : undefined,
    shadow:
      (alphaTest && map) || surface !== ""
        ? unlitShadowMaterial(
            { cull: shadowCull(cull), map, vertexColors, alphaTest: alphaTest && map, skinned, instanced, instanceColors, morph, mapTransform, prelude, surface },
            uColor,
            opts.alphaTest,
            opts.map,
            mapTransform ? (params.uMapTransform as number[]) : undefined,
          )
        : undefined,
  })
}

/** The options every lit material takes, `phong` and `standard` alike:
 * unlit's plus the surface maps, emission, baked light and shadow
 * receipt the light loop reads. */
export type LitOptions = UnlitOptions & {
  /** Sample `map` by WORLD position instead of UV - the value is the
   * texture repeats per world unit - blended across the three axis planes
   * by the normal. Tiles generated geometry at one density regardless of
   * each part's size or UVs; the map must be created with
   * `wrap: "repeat"`. */
  triplanar?: number
  /** A tangent-space normal map (OpenGL-style +Y, as glTF mandates),
   * sampled at the same uv as `map` and bending the lit normal - track
   * relief, kart panel lines, without triangles. The tangent frame is
   * built per fragment from screen-space derivatives (NORMAL_MAP in
   * `@solidrt/3d/glsl` - Three's untangented path), so ANY UV-mapped
   * geometry works with no tangent channel; the trade is mild seams on
   * mirrored UVs. Not with `triplanar` (which samples by world position).
   * Wants `mipmap: true` at creation like any map seen at distance. */
  normalMap?: TextureId
  /** How strongly the normal map bends the surface, default 1 (0 flattens
   * it). One float, as in Unity (_BumpScale) and Godot (normal_scale) -
   * not Three's Vector2, whose second component exists to flip
   * DirectX-style green channels. */
  normalScale?: number
  /** Light the surface emits, [r, g, b] 0..1, sRGB like `color` - added
   * after the lighting terms, unaffected by lights and shadows, fogged
   * like everything else. Defaults to WHITE when `emissiveMap` is given
   * (the map is the emission - fixing Three's black-default gotcha, where
   * an emissiveMap alone shows nothing) and to off otherwise. */
  emissive?: [number, number, number]
  /** Scales `emissive` in linear light, default 1: values above 1 for a
   * glow that tone mapping can bloom (Three's emissiveIntensity, Godot's
   * emission_energy_multiplier, glTF's KHR_materials_emissive_strength). */
  emissiveIntensity?: number
  /** A texture multiplying `emissive` per fragment - lamps, screens,
   * nitro glow baked into one map. Sampled at the same uv as `map`;
   * create it with `format: "rgba8-srgb"` like `map`. */
  emissiveMap?: TextureId
  /** A baked-light texture (an offline render, an AO+GI bake), sampled by
   * the geometry's aUV2 channel and ADDED to the light sum like the
   * hemisphere term - a fully baked scene runs with no lights at all
   * (Three's lightMap; Unity and Godot bake at scene level, but here the
   * material picks the program). The geometry must carry aUV2
   * (withAttribute) or add() throws. */
  lightMap?: TextureId
  /** Scales the lightMap, default 1. */
  lightMapIntensity?: number
  /**
   * Receive the scene's directional shadows (default true, like Godot and
   * Three): each casting light's term is multiplied by its shadow-map
   * factor (SHADOW in `@solidrt/3d/glsl`). `false` opts out - a material
   * that must never darken (an emissive surface, a far skybox) - and
   * drops the map sample from its program. A material option, not a
   * node flag as in Three, because the material picks the program (like
   * vertexColors and triplanar; Godot's `disable_receive_shadows`); in a
   * scene with no `castShadow` light the receiving variant draws exactly
   * like the opted-out one. Custom materials receive by declaring the
   * scene's shadow set (see SHADOW's doc) and composing `shadow` per light.
   */
  receiveShadow?: boolean
  /** GLSL at file scope for `surface`: uniforms (each an ordinary
   * per-entry param, `params` on the mesh or setMeshParams) and helper
   * functions. See the tier-2 look in agents/shaders.md "Custom looks". */
  prelude?: string
  /** GLSL declaring `void surface(inout Surface s)`, called once the
   * program has filled the Surface from the options (base from `color`,
   * the map and the vertex color; the normal, bent by the normal map;
   * emissive, the light model's fields) and before it shades: rewrite any
   * field or `discard`. Runs in the shadow twin too, so what it discards
   * casts no shadow (the twin sees a `prelude` uniform at its zero value:
   * mesh params reach the main entry only). One program per distinct
   * source, like every other option. */
  surface?: string
}

/** `phong`'s options: the lit set plus the Blinn-Phong highlight and the
 * environment mirror. */
export type PhongOptions = LitOptions & {
  /** Blinn-Phong highlight strength, 0..1 (default 0: pure diffuse). */
  specular?: number
  /** Highlight tightness, wide sheen (~8) to mirror dot (~150); default 30. */
  shininess?: number
  /** A texture whose RED channel scales `specular` per fragment (Three's
   * specularMap) - chrome and rubber on one mesh. With it, `specular`
   * defaults to 1 (the map is the strength). */
  specularMap?: TextureId
  /** Mirror the scene's environment (scene.setEnvironment), 0..1: the
   * face-on reflection weight, rising to 1 at grazing angles (Schlick) -
   * 1 is chrome, ~0.05 a glossy dielectric with rim reflections. The
   * reflection blurs with `shininess` (a wide sheen reflects a blurred
   * sky, a mirror dot a sharp one; the environment cube needs mipmaps
   * for the blur) and `specularMap`'s red scales it like `specular`.
   * Three's Phong `reflectivity` with MixOperation and a fresnel weight
   * (Three's default MultiplyOperation tints instead; not offered). Off
   * while the scene has no environment. Undefined declares no
   * environment sampler at all. */
  reflectivity?: number
}

// The phong program is built by phongFragment in ./glsl - the same builder an
// app calls to get a Blinn-Phong material with its own GLSL in it, composed from
// the same exported constants. What varies per flag: map x vertexColors x
// triplanar x receiveShadow x transparent x blend x cull (a class that shows back
// faces lights them with the normal flipped, else a double-sided leaf's
// back is black) x alphaTest (the cutoff itself is a per-entry uniform,
// one class for every value) x fog (the scene's fog composed last, or
// left out of the program) x the surface maps (normalMap, emissive /
// emissiveMap, specularMap, lightMap) x mapTransform. The key's
// dimensionality costs nothing by itself: classes are created lazily per
// combination USED, so the program count is the app's distinct material
// configurations, bounded by its material count, never by this tuple's
// width. An opaque class writes alpha 1 (see
// unlitFragment). Lights arrive through the scene's shared params (light
// nodes); the base color, map and highlight are per entry. The shadow set
// is shared too and indexed like the lights: one atlas sampler,
// directional light i's maps (one, or its cascades) as map slots
// uShadowFirst[i] .. + uShadowCount[i] with a tile rect and a matrix
// each, and its biases (target-level, bound by the scene); uShadowCount
// 0 means it does not cast; SHADOW_LOOKUP turns the index into the factor.
// The option combination that picks a lit class: the class-cache key is
// its values in this order, and the same object builds the program, so
// the two cannot drift apart. `phong` fills no slot - an app that does
// reaches for phongFragment directly, and owns the class it builds.
type LitClass = {
  map: boolean
  vertexColors: boolean
  triplanar: boolean
  transparent: boolean
  blend: BlendMode | undefined
  receiveShadow: boolean
  cull: CullMode
  alphaTest: boolean
  fog: boolean | "additive"
  normalMap: boolean
  emissive: boolean
  emissiveMap: boolean
  specularMap: boolean
  env: boolean
  lightMap: boolean
  mapTransform: boolean
  skinned: boolean
  instanced: boolean
  instanceColors: boolean
  morph: boolean
  // The tier-2 sources, "" for none: a source string is a fine key part.
  prelude: string
  surface: string
}

function litClassKey(c: LitClass): string {
  return Object.values(c).join("|")
}
let phongClasses = new Map<string, ShaderMaterialClass>()

/**
 * The Blinn-Phong material (Three's MeshPhongMaterial, Unity URP's Simple
 * Lit; Godot has no Phong): hemisphere ambient plus the scene's lights,
 * Lambert diffuse, optional Blinn-Phong highlight. Same options as unlit
 * (color, map, transparent, cull, alphaTest) plus vertexColors,
 * specular/shininess and triplanar mapping. One program per option
 * combination, one pipeline per vertex layout met, shared by every
 * instance - a thousand phong meshes still share one pipeline. No lights
 * set means black except for the hemisphere term, which also starts at
 * zero: set at least one of the two.
 */
export function phong(opts: PhongOptions = {}): Material {
  let uColor = premultipliedColor(opts.color ?? [1, 1, 1])
  let map = opts.map !== undefined
  let triplanar = map && opts.triplanar !== undefined
  let alphaTest = opts.alphaTest !== undefined
  let cull = opts.cull ?? "back"
  let normalMap = opts.normalMap !== undefined
  let emissiveMap = opts.emissiveMap !== undefined
  let emissive = opts.emissive !== undefined || emissiveMap
  let specularMap = opts.specularMap !== undefined
  let env = opts.reflectivity !== undefined
  let lightMap = opts.lightMap !== undefined
  let mapTransform = opts.mapTransform !== undefined
  if (env && !(Number.isFinite(opts.reflectivity) && opts.reflectivity! >= 0 && opts.reflectivity! <= 1)) {
    throw new Error("phong: reflectivity must be a number in 0..1, got " + opts.reflectivity)
  }
  if (triplanar && normalMap) throw new Error("phong: normalMap cannot combine with triplanar (normal maps sample by uv)")
  if (triplanar && mapTransform) throw new Error("phong: mapTransform cannot combine with triplanar (its repeat is the triplanar value)")
  if (mapTransform && !map && !normalMap && !emissiveMap && !specularMap) {
    throw new Error("phong: mapTransform without a map to transform")
  }
  let flags: LitClass = {
    map,
    vertexColors: opts.vertexColors === true,
    triplanar,
    transparent: opts.transparent ?? (opts.blend !== undefined && opts.blend !== "none"),
    blend: opts.blend,
    receiveShadow: opts.receiveShadow !== false,
    cull,
    alphaTest,
    fog: fogForm(opts.fog, opts.blend),
    normalMap,
    emissive,
    emissiveMap,
    specularMap,
    env,
    lightMap,
    mapTransform,
    skinned: opts.skinned === true,
    instanced: opts.instanced === true || opts.instanceColors === true,
    instanceColors: opts.instanceColors === true,
    morph: opts.morph === true,
    prelude: opts.prelude ?? "",
    surface: opts.surface ?? "",
  }
  let key = litClassKey(flags)
  let cls = phongClasses.get(key)
  if (cls === undefined) {
    cls = shaderMaterialClass({
      vertex: litVertex(flags),
      fragment: phongFragment(flags),
      shadowVertex: flags.instanced ? shadowDepthVertex(flags.skinned, true, flags.morph) : undefined,
      instanceBuffers: stockInstanceBuffers(flags.instanced, flags.instanceColors),
      instanceStyle: flags.instanceColors ? INSTANCE_COLOR_DEFAULT : undefined,
      transparent: flags.transparent,
      cutout: flags.alphaTest,
      blend: flags.blend,
      cull,
      label: "scene-phong-" + key,
    })
    phongClasses.set(key, cls)
  }
  let params: ShaderParams = {
    uColor,
    uSpecular: opts.specular ?? (specularMap ? 1 : SURFACE_DEFAULTS.specular),
    uShininess: opts.shininess ?? SURFACE_DEFAULTS.shininess,
  }
  if (triplanar) params.uTriplanar = opts.triplanar!
  if (alphaTest) params.uAlphaTest = opts.alphaTest!
  if (normalMap) params.uNormalScale = opts.normalScale ?? 1
  if (env) params.uReflectivity = opts.reflectivity!
  if (emissive) {
    let k = opts.emissiveIntensity ?? 1
    params.uEmissive = linearColor(opts.emissive ?? [1, 1, 1]).map(c => c * k)
  }
  if (lightMap) params.uLightMapIntensity = opts.lightMapIntensity ?? 1
  if (mapTransform) params.uMapTransform = mapTransformParam(opts.mapTransform!)
  let textures: TextureBindings | undefined
  if (map || normalMap || emissiveMap || specularMap || lightMap) {
    textures = {}
    if (map) textures.uMap = opts.map!
    if (normalMap) textures.uNormalMap = opts.normalMap!
    if (emissiveMap) textures.uEmissiveMap = opts.emissiveMap!
    if (specularMap) textures.uSpecularMap = opts.specularMap!
    if (lightMap) textures.uLightMap = opts.lightMap!
  }
  // A mapped cutout casts its cutout, triplanar included (the shadow
  // source resolves the base exactly as the main one does), and a
  // surface function casts its discards. A color-only alphaTest is a
  // constant over the mesh - all or nothing, and nothing needs no
  // program - so it keeps the plain cull-only variant.
  let material = cls.instance({
    params,
    textures,
    shadow:
      (alphaTest && map) || flags.surface !== ""
        ? litShadowMaterial(flags, uColor, opts.alphaTest, opts.triplanar, opts.map, mapTransform ? params.uMapTransform as number[] : undefined)
        : undefined,
  })
  return material
}

/** `standard`'s options: the lit set plus the metalness/roughness model. */
export type StandardOptions = LitOptions & {
  /** How metallic the surface is, 0..1 (default 0; 1 when `metalnessMap`
   * is given - the map is the value): a metal has no diffuse and
   * reflects tinted by `color`, a dielectric reflects 4% face-on.
   * Three's metalness; metallic in Godot, Unity and glTF. */
  metalness?: number
  /** Perceptual roughness, 0..1 (default 1): 0 a mirror, 1 fully matte;
   * it widens the highlight and blurs the environment reflection alike.
   * Unity's smoothness is 1 - roughness. */
  roughness?: number
  /** A texture whose BLUE channel scales `metalness` per fragment, and
   * `roughnessMap` one whose GREEN channel scales `roughness`: Three's
   * two options over glTF's ONE packed metallicRoughnessTexture, so
   * pass the same texture to both (createModel's `maps` does). Data
   * maps, created as plain rgba8; sampled at the same uv as `map`. */
  metalnessMap?: TextureId
  roughnessMap?: TextureId
}

// The `standard` class key: phong's minus the Blinn-Phong slots (env is
// always on, the environment being intrinsic to the model) plus the two
// packed maps. Its cutout shadow is the shared lit one, keyed on the
// subset in phong's order, so the two materials share shadow programs.
type StandardClass = Omit<LitClass, "specularMap" | "env"> & { metalnessMap: boolean; roughnessMap: boolean }

function standardClassKey(c: StandardClass): string {
  return Object.values(c).join("|")
}
let standardClasses = new Map<string, ShaderMaterialClass>()

function standardShadowFlags(c: StandardClass): LitClass {
  return {
    map: c.map,
    vertexColors: c.vertexColors,
    triplanar: c.triplanar,
    transparent: c.transparent,
    blend: c.blend,
    receiveShadow: c.receiveShadow,
    cull: c.cull,
    alphaTest: c.alphaTest,
    fog: c.fog,
    normalMap: c.normalMap,
    emissive: c.emissive,
    emissiveMap: c.emissiveMap,
    specularMap: false,
    env: false,
    lightMap: c.lightMap,
    mapTransform: c.mapTransform,
    skinned: c.skinned,
    instanced: c.instanced,
    instanceColors: c.instanceColors,
    morph: c.morph,
    prelude: c.prelude,
    surface: c.surface,
  }
}

/**
 * The metalness/roughness material, the look authored assets expect
 * (Three's MeshStandardMaterial, Godot's StandardMaterial3D, Unity's
 * Standard): the same base, maps, cutout, shadows, emissive, fog and
 * lights as `phong`, shaded with GGX specular (PBR in `@solidrt/3d/glsl`)
 * and the scene's environment sampled ALWAYS as the split sum over its
 * mip chain - no `reflectivity` switch, the environment is intrinsic to
 * the model. Light intensities read as phong's (1 lights a white matte
 * surface to 1). Without an environment set a metal shows only its
 * highlights - its diffuse is zero and there is nothing to reflect, as
 * in Three and Godot - so give the scene one. One program per option
 * combination, shared by every instance, like phong.
 */
export function standard(opts: StandardOptions = {}): Material {
  let uColor = premultipliedColor(opts.color ?? [1, 1, 1])
  let map = opts.map !== undefined
  let triplanar = map && opts.triplanar !== undefined
  let alphaTest = opts.alphaTest !== undefined
  let cull = opts.cull ?? "back"
  let normalMap = opts.normalMap !== undefined
  let emissiveMap = opts.emissiveMap !== undefined
  let emissive = opts.emissive !== undefined || emissiveMap
  let metalnessMap = opts.metalnessMap !== undefined
  let roughnessMap = opts.roughnessMap !== undefined
  let lightMap = opts.lightMap !== undefined
  let mapTransform = opts.mapTransform !== undefined
  let metalness = opts.metalness ?? (metalnessMap ? 1 : SURFACE_DEFAULTS.metalness)
  let roughness = opts.roughness ?? SURFACE_DEFAULTS.roughness
  if (!(Number.isFinite(metalness) && metalness >= 0 && metalness <= 1)) {
    throw new Error("standard: metalness must be a number in 0..1, got " + opts.metalness)
  }
  if (!(Number.isFinite(roughness) && roughness >= 0 && roughness <= 1)) {
    throw new Error("standard: roughness must be a number in 0..1, got " + opts.roughness)
  }
  if (triplanar && normalMap) throw new Error("standard: normalMap cannot combine with triplanar (normal maps sample by uv)")
  if (triplanar && (metalnessMap || roughnessMap)) {
    throw new Error("standard: metalnessMap and roughnessMap cannot combine with triplanar (they sample by uv)")
  }
  if (triplanar && mapTransform) throw new Error("standard: mapTransform cannot combine with triplanar (its repeat is the triplanar value)")
  if (mapTransform && !map && !normalMap && !emissiveMap && !metalnessMap && !roughnessMap) {
    throw new Error("standard: mapTransform without a map to transform")
  }
  let flags: StandardClass = {
    map,
    vertexColors: opts.vertexColors === true,
    triplanar,
    transparent: opts.transparent ?? (opts.blend !== undefined && opts.blend !== "none"),
    blend: opts.blend,
    receiveShadow: opts.receiveShadow !== false,
    cull,
    alphaTest,
    fog: fogForm(opts.fog, opts.blend),
    normalMap,
    emissive,
    emissiveMap,
    lightMap,
    mapTransform,
    skinned: opts.skinned === true,
    instanced: opts.instanced === true || opts.instanceColors === true,
    instanceColors: opts.instanceColors === true,
    morph: opts.morph === true,
    prelude: opts.prelude ?? "",
    surface: opts.surface ?? "",
    metalnessMap,
    roughnessMap,
  }
  let key = standardClassKey(flags)
  let cls = standardClasses.get(key)
  if (cls === undefined) {
    cls = shaderMaterialClass({
      vertex: litVertex(flags),
      fragment: standardFragment(flags),
      shadowVertex: flags.instanced ? shadowDepthVertex(flags.skinned, true, flags.morph) : undefined,
      instanceBuffers: stockInstanceBuffers(flags.instanced, flags.instanceColors),
      instanceStyle: flags.instanceColors ? INSTANCE_COLOR_DEFAULT : undefined,
      transparent: flags.transparent,
      cutout: flags.alphaTest,
      blend: flags.blend,
      cull,
      label: "scene-standard-" + key,
    })
    standardClasses.set(key, cls)
  }
  let params: ShaderParams = { uColor, uMetalness: metalness, uRoughness: roughness }
  if (triplanar) params.uTriplanar = opts.triplanar!
  if (alphaTest) params.uAlphaTest = opts.alphaTest!
  if (normalMap) params.uNormalScale = opts.normalScale ?? 1
  if (emissive) {
    let k = opts.emissiveIntensity ?? 1
    params.uEmissive = linearColor(opts.emissive ?? [1, 1, 1]).map(c => c * k)
  }
  if (lightMap) params.uLightMapIntensity = opts.lightMapIntensity ?? 1
  if (mapTransform) params.uMapTransform = mapTransformParam(opts.mapTransform!)
  let textures: TextureBindings | undefined
  if (map || normalMap || emissiveMap || metalnessMap || roughnessMap || lightMap) {
    textures = {}
    if (map) textures.uMap = opts.map!
    if (normalMap) textures.uNormalMap = opts.normalMap!
    if (emissiveMap) textures.uEmissiveMap = opts.emissiveMap!
    if (metalnessMap) textures.uMetalnessMap = opts.metalnessMap!
    if (roughnessMap) textures.uRoughnessMap = opts.roughnessMap!
    if (lightMap) textures.uLightMap = opts.lightMap!
  }
  return cls.instance({
    params,
    textures,
    shadow:
      (alphaTest && map) || flags.surface !== ""
        ? litShadowMaterial(standardShadowFlags(flags), uColor, opts.alphaTest, opts.triplanar, opts.map, mapTransform ? params.uMapTransform as number[] : undefined)
        : undefined,
  })
}

let litShadowClasses = new Map<string, ShaderMaterialClass>()

/** The shadow variant of a discarding lit material: litShadowFragment on
 * the same vertex stage, culling the side the material's own pipeline
 * keeps (Three's shadowSide rule), instanced with the same values so the
 * cutout it casts is the one it draws. Its params carry only the uniforms
 * its program declares - per-entry params reject unknown names. One class
 * per lit class, an instance per material. */
function litShadowMaterial(
  flags: LitClass,
  uColor: number[],
  uAlphaTest: number | undefined,
  triplanar: number | undefined,
  uMap: TextureId | undefined,
  uMapTransform?: number[],
): Material {
  // A skinned cutout keeps its skinning (flags.skinned rides into the
  // key and the vertex stage), so the shadow it casts is posed: the
  // shadow entry merges the mesh's uBones binding (Material.skinned).
  let key = litClassKey(flags)
  let cls = litShadowClasses.get(key)
  if (cls === undefined) {
    let fragment = litShadowFragment(flags)
    if (fragment === undefined) throw new Error("litShadowMaterial: " + key + " cannot discard")
    cls = shaderMaterialClass({
      vertex: litVertex(flags),
      fragment,
      cull: shadowCull(flags.cull),
      instanceBuffers: stockInstanceBuffers(flags.instanced, flags.instanceColors),
      label: "scene-lit-shadow-" + key,
    })
    litShadowClasses.set(key, cls)
  }
  let params: ShaderParams = { uColor }
  if (flags.alphaTest) params.uAlphaTest = uAlphaTest!
  if (flags.triplanar) params.uTriplanar = triplanar!
  if (uMapTransform !== undefined) params.uMapTransform = uMapTransform
  let material = cls.instance({ params, textures: flags.map ? { uMap: uMap! } : undefined })
  // Only triplanar sampling and a surface function read the normal here:
  // everywhere else the linker drops vNormal and uNormal reflects
  // inactive, so writing it per move would warn every time. The value
  // cannot matter, skip the write.
  if (!flags.triplanar && flags.surface === "") material.normalMatrix = false
  return material
}

// The shadow depth pass: position only, no color of interest (the target's
// depth texture is the output; the color write is the pipeline's minimum).
// Front faces culled, Three's shadowSide default: the map holds each
// caster's BACK surface, so a receiving front face at the same depth
// compares lit without a bias and acne needs no fighting on closed meshes.
// The skinned form applies the skin matrix first, so a posed caster's
// depth is its pose (the entry's uBones binding comes from the mesh, see
// Material.skinned); the instanced form places each copy by its instance
// matrix, so a fleet casts where its records stand - the stock instanced
// materials pass it as their class's shadowVertex.
function shadowDepthVertex(skinned: boolean, instanced: boolean, morphed = false): string {
  let base = morphed ? "morphPos" : "aPos"
  let local = skinned ? `(skin * vec4(${base}, 1.0))` : `vec4(${base}, 1.0)`
  return glsl`
  in vec3 aPos;
  ${morphed ? MORPH_DECLS : ""}
  ${skinned ? SKIN_DECLS : ""}
  ${instanced ? INSTANCE_MATRIX : ""}
  uniform mat4 uModel;
  uniform mat4 uViewProj;
  void main() {
    ${morphed ? MORPH_APPLY_POSITION : ""}
    ${skinned ? SKIN_MATRIX : ""}
    gl_Position = uViewProj * uModel * ${instanced ? `(instanceMatrix() * ${local})` : local};
  }
`
}

const SHADOW_DEPTH_FRAGMENT = glsl`
  void main() {
    fragColor = vec4(1.0);
  }
`

// The same depth fragment as a complete source: the fragment of a
// shadowVertex class whose sources are complete (`header: false`), since
// one header flag covers both stages of a class.
const SHADOW_DEPTH_COMPLETE = glsl`#version 300 es
  precision highp float;
  out vec4 fragColor;
  void main() {
    fragColor = vec4(1.0);
  }
`

let shadowDepth = new Map<string, Material>()

/** The override material of a scene's shadow view (internal): one class
 * per cull mode x skinned for the app, built on first use. The default,
 * "front", is the caster's back surface (see above); a material culling
 * or skinning otherwise carries its own variant as Material.shadow. */
export function shadowDepthMaterial(cull: CullMode = "front", skinned = false, morphed = false): Material {
  let key = cull + (skinned ? "|skinned" : "") + (morphed ? "|morphed" : "")
  let material = shadowDepth.get(key)
  if (material === undefined) {
    material = shaderMaterialClass({
      vertex: shadowDepthVertex(skinned, false, morphed),
      fragment: SHADOW_DEPTH_FRAGMENT,
      cull,
      label: "scene-shadow-depth-" + key,
    }).instance()
    shadowDepth.set(key, material)
  }
  return material
}

/** The shadow pass's cull for a material's cull: the opposite side
 * (Three's shadowSide default), none stays none. */
function shadowCull(cull: CullMode): CullMode {
  return cull === "none" ? "none" : cull === "back" ? "front" : "back"
}

/** "back" unskinned unmorphed maps to the default depth material, so its
 * variant is undefined; a skinned or morphed class always needs its own
 * (the default does neither). */
function shadowVariant(cull: CullMode, skinned: boolean, morphed: boolean): Material | undefined {
  if (cull === "back" && !skinned && !morphed) return undefined
  return shadowDepthMaterial(shadowCull(cull), skinned, morphed)
}

let unlitShadowClasses = new Map<string, ShaderMaterialClass>()

/** The flags an unlit shadow twin is keyed and built on: the shadow
 * cull, the source options the discard depends on, and the vertex
 * stage's own (skinning, instancing, morphing, so the cutout casts its
 * pose and placement). */
type UnlitShadowFlags = {
  cull: CullMode
  map: boolean
  vertexColors: boolean
  alphaTest: boolean
  skinned: boolean
  instanced: boolean
  instanceColors: boolean
  morph: boolean
  mapTransform: boolean
  prelude: string
  surface: string
}

/** The shadow variant of a discarding unlit material: unlitShadowFragment
 * on the same vertex stage (skinned when the material skins, so the
 * cutout casts its pose), litShadowMaterial's unlit twin. unlit()
 * discards through the mapped cutout and through a surface function,
 * so what varies is the shadow cull, the source flags and the sources
 * themselves - one class per combination. An instance per material (its
 * map, color, cutoff, transform); a prelude uniform reaches the twin at
 * its zero value, mesh params going to the main entry only. */
function unlitShadowMaterial(flags: UnlitShadowFlags, uColor: number[], uAlphaTest: number | undefined, uMap: TextureId | undefined, uMapTransform?: number[]): Material {
  let key = [flags.cull, flags.map, flags.vertexColors, flags.alphaTest, flags.skinned, flags.instanced, flags.instanceColors, flags.morph, flags.mapTransform, flags.prelude, flags.surface].join("|")
  let cls = unlitShadowClasses.get(key)
  if (cls === undefined) {
    let fragment = unlitShadowFragment({
      map: flags.map,
      vertexColors: flags.vertexColors,
      alphaTest: flags.alphaTest,
      mapTransform: flags.mapTransform,
      instanceColors: flags.instanceColors,
      prelude: flags.prelude,
      surface: flags.surface,
    })
    if (fragment === undefined) throw new Error("unlitShadowMaterial: the options cannot discard")
    cls = shaderMaterialClass({
      vertex: unlitVertex({ vertexColors: flags.vertexColors, skinned: flags.skinned, instanced: flags.instanced, instanceColors: flags.instanceColors, morph: flags.morph }),
      fragment,
      cull: flags.cull,
      instanceBuffers: stockInstanceBuffers(flags.instanced, flags.instanceColors),
      label: "scene-unlit-shadow-" + key,
    })
    unlitShadowClasses.set(key, cls)
  }
  let params: ShaderParams = { uColor }
  if (flags.alphaTest) params.uAlphaTest = uAlphaTest!
  if (uMapTransform !== undefined) params.uMapTransform = uMapTransform
  return cls.instance({ params, textures: flags.map ? { uMap: uMap! } : undefined })
}

/** The sprite material's options: unlit's, minus instancing (the billboard stage
 * places one quad per mesh; an instanced billboard field is a custom
 * class's vertex stage) and minus vertexColors (the quad is the stage's
 * own, with no color channel). */
export type SpriteMaterialOptions = Omit<UnlitOptions, "instanced" | "instanceColors" | "vertexColors"> & {
  /** Which way the quad turns to face the camera. `"full"` (default,
   * Three's Sprite): both axes follow the view, the quad is always flat
   * to the screen. `"fixed-y"` (Godot's BILLBOARD_FIXED_Y): only the yaw
   * follows the camera, the quad stays upright on world y - trees and
   * standing characters, the classic sprite. */
  billboard?: "full" | "fixed-y"
  /** A procedural falloff over the quad, so a glow, flare or puff needs
   * no texture: `"radial"` multiplies the base (color and alpha, the
   * premultiplied rule) by `(1 - 2 * |uv - 0.5|)^falloff` clamped over
   * the inscribed disc, composing with a `map` (the map's alpha times the
   * disc). Absent, a mapless sprite is a hard square. */
  shape?: "radial"
  /** The radial falloff's exponent (default 1: linear to the rim; 2 a
   * soft puff, 0.5 a hard-edged disc), the per-entry `uFalloff`. Needs
   * `shape`. */
  falloff?: number
  /**
   * The screen-size clamp's floor, pixels (default 0: off): however far
   * the camera is, the quad draws at least this big on its clamp side,
   * scaled uniformly about its anchor so its aspect holds - a marker or
   * handle that stays findable at distance. The floor answers the zoom,
   * not a squash: the clamp side is the mesh's own smaller scale (x or y)
   * times the most its parents stretch it (`spatial.clampSide`), which
   * under uniform parents is the smaller drawn side. A parent that scales
   * per axis counts as zoom on its larger axis, so its squash never grows
   * the quad and its stretch can leave the thin side below the floor: a
   * 1 x 1 sprite under a parent of scale [4, 1, 1] with a floor of 16 at
   * 0.5 px per unit draws 16 x 4 px. The mesh's own scale going to 0
   * under a floor still grows the quad, as it always has. The vertex
   * stage scales by
   * the pixels one world unit covers at the quad's depth (the depth
   * alone, no foreshortening), so it is right under perspective and
   * orthographic cameras alike, and `pick` tests the drawn quad. The
   * per-entry `uScreenPx.x`; a per-mesh `params` may override the pair.
   * A floored sprite's mesh turns its frustum culling off (its quad can
   * exceed its box far away). Finite, >= 0.
   */
  minScreenPx?: number
  /**
   * The clamp's ceiling, pixels (default 0: off): the quad draws at most
   * this big on its clamp side (the floor's measure) however close the
   * camera comes. Equal
   * to `minScreenPx` it is a constant screen size, Three's
   * `sizeAttenuation: false`, and `scale` then carries the aspect alone.
   * The per-entry `uScreenPx.y`. Never below a floor that is on.
   */
  maxScreenPx?: number
  /**
   * Which point of the quad sits on the mesh's position: a fraction of the
   * quad from the picture's left and top edge (default 0.5, 0.5, the
   * center; any number finite as a 32-bit float), the same unit as a 2d sprite's and a core
   * detached box's anchor - `anchorY` counts from the top of the picture,
   * so `anchorY: 1` stands the sprite on its position. The screen-size
   * clamp scales about it, and `pick` (which has a camera) tests the quad
   * it places. The scene index holds the sprite as a box in world axes
   * that does not turn with the node, which the spatial core derives
   * from the sprite's world matrix at every flush that moves it, with w,
   * h the lengths of its world x and y columns (its size, any ancestor's
   * scale included) and `mx = max(|anchorX|, |1 - anchorX|)`, `my`
   * likewise: for `billboard: "full"` the cube about the position of
   * half extent `hypot(mx * w, my * h)`, through the quad's farthest
   * corner at any facing; for `"fixed-y"` the upright column the quad
   * sweeps as it yaws, `mx * w` about the position on x and z and the
   * quad's own height range, widened down or up to the position's
   * height (a ceiling shrinks the quad toward it). It follows a scaled
   * ancestor and a scale the core animates (a transition, a clip, a
   * spring) with no JS call, and holds for a scale of 0 on any axis. The
   * camera-free raycast, the volume queries, collisions and frustum
   * culling see that box, so for them a sprite is larger than it draws,
   * a fixed-y one by its column. The per-entry `uAnchor`; a
   * per-mesh `params: { uAnchor: [x, y] }` (two finite numbers, checked
   * as these are) may override it, as `uScreenPx` is overridden. null
   * (the default) is the center, 0.5, as in core and 2d.
   */
  anchorX?: number | null
  anchorY?: number | null
}

/** Whether `v` is finite as the 32-bit float a uniform and the core's
 * billboard rect hold it in: a finite number past that range (1e39) is
 * not. A sprite's anchor is checked with it before anything takes it. */
export function finiteF32(v: number): boolean {
  return Number.isFinite(Math.fround(v))
}

// The billboard vertex stages: the unit quad's corners placed along the
// camera axes at the mesh's world position, with the quad's size read
// off uModel's column lengths so `scale` sizes the sprite like any mesh,
// then clamped on screen (core's screenSizeScale over uScreenPx, the
// material's minScreenPx/maxScreenPx; identity at [0, 0]) by its clamp
// side, uClampSide, which the core writes with uModel for a sprite that
// clamps (spatial.clampSide: the mesh's own smaller scale times the most
// its parents stretch it, so a parent's squash never grows a floored
// sprite; an unclamped sprite's side goes unwritten, and the clamp ignores
// it with both bounds off), and placed so
// the anchor (uAnchor, fractions of the quad from the picture's left and
// top; the unit quad's y points up, the picture's down) sits on the
// center, so the clamp scales about the anchor. The rotation
// part of uModel is otherwise ignored (the camera decides the facing).
// Fixed-y takes the yaw from the camera-to-center direction flattened
// onto XZ; straight above or below there is no yaw to take, so the quad
// falls back to facing +z rather than dividing by zero. The scene's pick
// rebuilds exactly this quad (scene.ts spriteQuadHit); the two must
// agree.
//
// The pixels one world unit covers at the quad's depth: the center and
// the center one camera-up unit away, projected, are half a viewport
// height apart per NDC unit. Depth alone, no foreshortening, from the
// shared uniforms only, and the same under an orthographic camera (clip
// w is 1 there).
const SPRITE_PX_PER_UNIT = glsl`
  float spritePxPerUnit(vec3 center) {
    vec4 c = uViewProj * vec4(center, 1.0);
    vec4 u = uViewProj * vec4(center + uCamUp, 1.0);
    return abs(u.y / u.w - c.y / c.w) * 0.5 * uViewport.y;
  }
`

const SPRITE_VERTEX_SRC = glsl`
  in vec3 aPos;
  in vec2 aUV;
  out vec2 vUv;
  out vec3 vWorldPos;
  uniform mat4 uModel;
  uniform mat4 uViewProj;
  uniform vec3 uCamRight;
  uniform vec3 uCamUp;
  uniform vec2 uViewport;
  uniform vec2 uScreenPx;
  uniform vec2 uAnchor;
  uniform float uClampSide;
  ${SCREEN_SIZE_GLSL}
  ${SPRITE_PX_PER_UNIT}

  void main() {
    vec3 center = uModel[3].xyz;
    vec2 size = vec2(length(uModel[0].xyz), length(uModel[1].xyz));
    size *= screenSizeScale(uClampSide, spritePxPerUnit(center), uScreenPx);
    vec2 corner = vec2(aPos.x - (uAnchor.x - 0.5), aPos.y - (0.5 - uAnchor.y)) * size;
    vec3 world = center + uCamRight * corner.x + uCamUp * corner.y;
    vWorldPos = world;
    gl_Position = uViewProj * vec4(world, 1.0);
    vUv = aUV;
  }
`

const SPRITE_FIXED_Y_VERTEX_SRC = glsl`
  in vec3 aPos;
  in vec2 aUV;
  out vec2 vUv;
  out vec3 vWorldPos;
  uniform mat4 uModel;
  uniform mat4 uViewProj;
  uniform vec3 uCamPos;
  uniform vec3 uCamUp;
  uniform vec2 uViewport;
  uniform vec2 uScreenPx;
  uniform vec2 uAnchor;
  uniform float uClampSide;
  ${SCREEN_SIZE_GLSL}
  ${SPRITE_PX_PER_UNIT}

  void main() {
    vec3 center = uModel[3].xyz;
    vec2 size = vec2(length(uModel[0].xyz), length(uModel[1].xyz));
    size *= screenSizeScale(uClampSide, spritePxPerUnit(center), uScreenPx);
    vec3 toCam = uCamPos - center;
    toCam.y = 0.0;
    float len = length(toCam);
    vec3 right = len > 1e-6 ? vec3(toCam.z, 0.0, -toCam.x) / len : vec3(1.0, 0.0, 0.0);
    vec2 corner = vec2(aPos.x - (uAnchor.x - 0.5), aPos.y - (0.5 - uAnchor.y)) * size;
    vec3 world = center + right * corner.x + vec3(0.0, corner.y, 0.0);
    vWorldPos = world;
    gl_Position = uViewProj * vec4(world, 1.0);
    vUv = aUV;
  }
`

let spriteClasses = new Map<string, ShaderMaterialClass>()

/**
 * A sprite material: unlit color/map on a quad that turns to face the
 * camera in the vertex stage (the shared uCamRight/uCamUp basis, or
 * uCamPos for fixed-y), so a thousand sprites cost no per-frame JS. Draw
 * it with createSprite / `<Sprite>`, which supply the unit quad; on other
 * geometry the vertex stage still flattens every vertex onto the camera
 * plane. Unlike unlit, `transparent` defaults to TRUE - sprites are cutouts
 * far more often than not (Three's SpriteMaterial default) - pass false
 * for an opaque one. Culling is off: a camera-facing quad has no back.
 * `minScreenPx`/`maxScreenPx` clamp the quad's size on screen (the
 * per-entry uScreenPx, so sprites sharing the material share the clamp
 * and one draw; a per-mesh `params` override takes a mesh its own); the
 * scene's pick tests the drawn quad, and a floored sprite's mesh is never
 * frustum-culled. `anchorX`/`anchorY` place the quad by a point of it
 * (the per-entry uAnchor, shared and overridden the same way).
 */
export function sprite(opts: SpriteMaterialOptions = {}): Material {
  // Excluded by the type and checked for a JS caller: the billboard stage
  // has no instance placement and no vertex channel, so the flags would
  // otherwise be ignored.
  if ((opts as UnlitOptions).instanced || (opts as UnlitOptions).instanceColors || (opts as UnlitOptions).vertexColors) {
    throw new Error("sprite: instanced, instanceColors and vertexColors are not sprite options (one billboard quad per mesh)")
  }
  let uColor = premultipliedColor(opts.color ?? [1, 1, 1])
  let map = opts.map !== undefined
  let blend = opts.blend
  let transparent = opts.transparent !== false
  let fixedY = opts.billboard === "fixed-y"
  let fog = fogForm(opts.fog, blend)
  let radial = opts.shape === "radial"
  if (opts.shape !== undefined && !radial) throw new Error('sprite: shape must be "radial", got ' + opts.shape)
  if (opts.falloff !== undefined && !radial) throw new Error("sprite: falloff needs shape")
  if (opts.falloff !== undefined && !(Number.isFinite(opts.falloff) && opts.falloff > 0)) throw new Error("sprite: falloff must be a positive number, got " + opts.falloff)
  let minScreenPx = opts.minScreenPx ?? 0
  let maxScreenPx = opts.maxScreenPx ?? 0
  checkScreenSize("sprite", minScreenPx, maxScreenPx)
  // The default anchor: the quad's center.
  let anchorX = opts.anchorX ?? 0.5
  let anchorY = opts.anchorY ?? 0.5
  if (!(finiteF32(anchorX) && finiteF32(anchorY))) {
    throw new Error(`sprite: anchorX and anchorY must be finite numbers (as 32-bit floats), got ${opts.anchorX}, ${opts.anchorY}`)
  }
  let prelude = opts.prelude ?? ""
  let surface = opts.surface ?? ""
  let key = [map, transparent, blend, fixedY, fog, radial, prelude, surface].join("|")
  let cls = spriteClasses.get(key)
  if (cls === undefined) {
    cls = shaderMaterialClass({
      vertex: fixedY ? SPRITE_FIXED_Y_VERTEX_SRC : SPRITE_VERTEX_SRC,
      fragment: unlitFragment({ map, transparent, fog, radial, prelude, surface }),
      transparent,
      blend,
      cull: "none",
      label: "scene-sprite-" + key,
    })
    spriteClasses.set(key, cls)
  }
  let params: ShaderParams = { uColor, uScreenPx: [minScreenPx, maxScreenPx], uAnchor: [anchorX, anchorY] }
  if (radial) params.uFalloff = opts.falloff ?? 1
  let material = cls.instance({ params, textures: map ? { uMap: opts.map! } : undefined })
  material.billboard = fixedY ? "fixed-y" : "full"
  return material
}

/** The attributes `material` reads that `layout` does not carry (name and
 * format) - empty when the pair is drawable. */
export function missingAttributes(material: Material, geometry: Geometry): VertexAttribute[] {
  let missing: VertexAttribute[] = []
  for (let attr of material.attributes()) {
    // A format matches a shader `in` by component count and kind: a
    // packed color feeds `in vec4 aColor` like a float one, byte joints
    // feed `in uvec4 aJoints` like 32-bit ones. Any stream may carry it.
    let slot = geometrySlot(geometry, attr.name)
    if (slot === null || !formatFeeds(slot.format, attr.format)) missing.push(attr)
  }
  return missing
}

// The scene-background pass (scene.setBackground). The vertex stage is the
// engine's own attributeless fullscreen triangle (gl_VertexID, no vertex
// buffer), emitting the SAME vUV the shader-target contract provides: 0..1
// with origin at the displayed top-left - so a backdrop fragment written
// for createShaderTexture ports verbatim - plus vRay, the world-space
// view ray through the pixel: the vertex's own clip position carried back
// to world at the near and far planes through the camera's shared
// uInvViewProj, far minus near. Linear interpolation is exact for it
// (at a fixed clip depth the unprojected point is affine in clip x, y
// under either projection), and under an orthographic camera every ray is
// the camera's forward. Unnormalized: a sky fragment normalizes it.
const BACKGROUND_VERTEX = glsl`
  uniform mat4 uInvViewProj;
  out vec2 vUV;
  out vec3 vRay;
  void main() {
    vec2 p = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));
    vUV = p;
    vec2 ndc = p * 2.0 - 1.0;
    vec4 near = uInvViewProj * vec4(ndc, -1.0, 1.0);
    vec4 far = uInvViewProj * vec4(ndc, 1.0, 1.0);
    vRay = far.xyz / far.w - near.xyz / near.w;
    gl_Position = vec4(ndc, 0.0, 1.0);
  }
`

// Pipeline fragments get no vUV from the engine header (a pipeline's
// varyings are its own), so the background slot prepends the full
// shader-target fragment contract itself under `header: true`: vUV,
// fragColor, iResolution and its own vRay. A complete source
// (`header: false`) declares them itself. A sky writes linear light like
// every scene fragment; the target's resolve exposes, tone maps and
// encodes it.
const BACKGROUND_FRAGMENT_PREAMBLE =
  "#version 300 es\nprecision highp float;\nin vec2 vUV;\nin vec3 vRay;\nout vec4 fragColor;\nuniform vec2 iResolution;\n"

// The skybox fragment behind setBackground({ cube }): the view ray through
// the sky's rotation (the INVERSE turn, written by skyboxParams, so the
// sky itself turns by +rotation like a node would), then the cube lookup
// times the intensity, written as linear light like every lit pixel.
// Opaque: the skybox replaces the clearColor exactly as a GLSL
// background does.
export const SKYBOX_FRAGMENT = glsl`
  uniform samplerCube uSky;
  uniform float uSkyIntensity;
  uniform mat4 uSkyRotation;
  ${BLEND_SPACE}
  void main() {
    vec3 dir = mat3(uSkyRotation) * normalize(vRay);
    fragColor = vec4(blendSpaceOutput(max(texture(uSky, dir).rgb * uSkyIntensity, vec3(0.0)), 1.0), 1.0);
  }
`

/** The scene's background pipeline (internal - reached via
 * scene.setBackground): depth-free, attributeless, drawn as entry zero of
 * the scene pass. `header` prepends the background's fragment contract;
 * false compiles `fragment` as written. */
export function backgroundPipeline(fragment: string, header: boolean, label: string): { pipeline: RenderPipelineId; program: ProgramId } {
  let vs = compileShader("vertex", BACKGROUND_VERTEX, { header: true })
  let fs = compileShader("fragment", header ? BACKGROUND_FRAGMENT_PREAMBLE + fragment : fragment, { header: false })
  let program = linkProgram(vs, fs, { label })
  destroyShader(vs)
  destroyShader(fs)
  let pipeline = createRenderPipeline(program, { label })
  return { pipeline, program }
}

/** A target's resolve pipeline (internal - reached via SceneOptions.resolve
 * and scene.setResolve): depth-free, attributeless, the one entry of the
 * resolve target. The pass is the runtime's covering triangle
 * (compileFragmentProgram), over a fragment that samples the scene buffer
 * once and ends in resolveColor. With `header` the fragment contract is
 * prepended and resolveFragment's `uScene` and RESOLVE set are declared over
 * `fragment`; without it `fragment` is a complete source that declares
 * `uScene` itself, and the RESOLVE set is not injected. */
export function resolvePipeline(fragment: string, header: boolean, label: string): { pipeline: RenderPipelineId; program: ProgramId } {
  let program = compileFragmentProgram(header ? resolveFragment(fragment) : fragment, { header, label })
  let pipeline = createRenderPipeline(program, { label })
  return { pipeline, program }
}

/** The class half of a shader material: sources and pipeline state, the
 * things one compiled program fixes. */
export type ShaderMaterialClassOptions = {
  /**
   * Vertex stage GLSL. MUST declare and use `uniform mat4 uModel` (the
   * mesh's world matrix, written per entry whenever the mesh moves) and
   * `uniform mat4 uViewProj` (the camera's view-projection, shared by the
   * whole scene target and written once per camera move) - transform with
   * `uViewProj * uModel * vec4(aPos, 1.0)`; a source mentioning neither
   * throws right here. Both are RELATIVE to the target's render origin
   * (the arena keeps the world in f64 and uploads f32 around a point
   * near the camera): uModel's translation, uCamPos and so `uModel *
   * aPos` are origin-relative, consistent with each other, and `uniform
   * vec3 uOrigin` (shared like uViewProj) adds the absolute world back
   * where an effect needs it. The rest of the standard uniform set is
   * opt-in by declare-and-use: `uniform mat4 uNormal` (either stage)
   * receives the world inverse-transpose beside uModel - take
   * `mat3(uNormal)` for normals, correct under non-uniform scale - and
   * `uniform vec3 uCamPos` the camera's position, shared like uViewProj
   * (the specular / fresnel view vector: `uCamPos - worldPos`). Declare
   * any of the
   * geometry's `in` attributes by name (the standard aPos vec3, aNormal
   * vec3, aUV vec2, or any channel appended with withAttribute);
   * undeclared ones are skipped. What the program READS is the engine's
   * word (reflected from the linked program, so an `in` the compiler
   * dropped does not count); one the mesh's geometry layout does not
   * carry (name and format) throws at add() - so `in vec4 aColor` needs
   * withColors() geometry. The class builds one pipeline per layout its
   * meshes bring, the program compiles once.
   * `@solidrt/3d/glsl` exports a standard
   * vertex stage and lighting pieces built on exactly this contract.
   */
  vertex: string
  fragment: string
  /**
   * Prepend the standard pipeline header (`#version 300 es`, precision,
   * `iResolution`, and `fragColor` on the fragment) to both stages, and to
   * `shadowVertex` (default true). `false` compiles complete sources as
   * written, each starting with `#version 300 es`. One flag for every
   * stage of the class; the source is never sniffed, and the wrong flag
   * throws at the compile with the fix in the message.
   */
  header?: boolean
  /**
   * Instance buffers: one layout per per-instance buffer (`{ attributes
   * }`: any vertex format, tightly packed in list order like a geometry
   * layout; stepMode is "instance" by definition here). The vertex stage
   * reads the attributes as `in` variables beside the geometry layout's
   * own, and each drawn instance gets one record from each buffer. A
   * class with instance buffers makes INSTANCED materials: attach their
   * meshes with createInstancedMesh or createRecordMesh, which carry the
   * records as streams - a createMesh mesh is rejected at add(). An
   * instanced mesh binds the core's matrix records (the first buffer,
   * INSTANCE_MATRIX_ATTRIBUTES exactly) and the app's style records (the
   * second: any layout, written per instance with setInstanceStyle); a
   * record mesh's buffers are all the app's, its records whatever the
   * stage reads (a position/yaw/scale record beats four vec4 columns for
   * a JS-stepped fleet, and the composed uModel still places the whole
   * population). Every stream is written through instanceAttribute and
   * published with updateRecords.
   */
  instanceBuffers?: VertexBufferLayout[]
  /** The style record a fresh instance starts with (one value per
   * component of the second instance buffer's attributes, in order);
   * default zeros. The identity of whatever the stage does with the
   * record - white for a multiplied tint. */
  instanceStyle?: ArrayLike<number>
  /**
   * The class's vertex stage reduced to POSITION - the instance
   * placement, a displacement, whatever moves vertices, minus every
   * color/normal/uv output - for the shadow pass. With it the class's
   * instances cast: a shadow view draws their meshes with a depth
   * pipeline built from this stage and the shared depth fragment
   * (culling the side the class culls, binding the instance slots this
   * stage reads - the records always, a style slot only when it names
   * one of its attributes), so
   * an instanced fleet's shadows land where its records put the
   * vertices. Same standard-uniform contract as `vertex` (uModel and
   * uViewProj required); one extra program per class, built at first
   * cast. Without it, instanced meshes are SKIPPED by shadow views
   * (`castShadow` does nothing for them) - a non-instanced class needs
   * it only when its vertex stage moves vertices. Depth-only: a cutout's
   * discard still goes through the `shadow` instance option.
   */
  shadowVertex?: string
  /** Blend over what is behind, with the scene sorting this material's
   * meshes back-to-front after the opaque ones (see Material.transparent).
   * Sets the pipeline defaults blend "alpha" and depthWrite false; the
   * fragment must write premultiplied output (`vec4(rgb * a, a)`). Defaults
   * to true whenever `blend` is set to anything but "none": every blended
   * draw belongs after the opaques so it depth-tests against them, and
   * back-to-front is harmless for the order-independent modes. */
  transparent?: boolean
  /** The fragment discards (an alpha test of its own): the scene draws
   * this material's meshes in the cutout queue, after the solid opaques
   * (see Material.cutout). Ignored on a transparent material, which sorts
   * as one. */
  cutout?: boolean
  /** Pipeline state; defaults match unlit: depth: true, cull: "back",
   * and for transparent materials blend "alpha", depthWrite: false. */
  depth?: boolean
  depthWrite?: boolean
  blend?: BlendMode
  cull?: CullMode
  label?: string
}

/** The instance half of a shader material: uniform seeds and sampler
 * bindings for one parameterisation of a class's program. */
export type ShaderMaterialInstanceOptions = {
  /** Uniform seeds beyond the standard set; update per mesh later with
   * setMeshParams. */
  params?: ShaderParams
  textures?: TextureBindings
  /** The depth variant a shadow view draws this instance with (see
   * Material.shadow): a cutout's discard, a placement the class-level
   * `shadowVertex` cannot express. Default: the class's shadowVertex
   * depth material when one is declared, else the depth pass with this
   * class's cull side, skinned like the class when its vertex skins by
   * uBones and morphed like it when its vertex morphs by uMorphs. */
  shadow?: Material
}

export type ShaderMaterialOptions = ShaderMaterialClassOptions & ShaderMaterialInstanceOptions

/**
 * One program and pipeline, many parameterisations: the class/instance
 * split unlit has internally, for your own GLSL. `instance()` returns a
 * Material sharing the class's pipeline with its own params/textures - the
 * class compiles once, and dispose() is on the class alone (instances hold
 * nothing of their own).
 */
export type ShaderMaterialClass = {
  instance(opts?: ShaderMaterialInstanceOptions): Material
  /** Destroy the shared program and pipeline. Instances still in use draw
   * nothing valid afterwards. */
  dispose(): void
}

/**
 * A material class from your own GLSL: `header` (default true) prepends the
 * standard pipeline header (`fragColor`, `iResolution`) to both stages, and
 * a class of complete sources passes `header: false` (see
 * ShaderMaterialClassOptions.header). Two
 * calls with identical sources compile two programs - there is no dedupe by
 * source value (a hidden cache keyed by content is the anti-pattern the GPU
 * layer avoids throughout); the class IS the app-owned split. Create one
 * per program at app scope, `instance()` per look, and `dispose()` the class
 * when the app is done with the look for good.
 */
export function shaderMaterialClass(opts: ShaderMaterialClassOptions): ShaderMaterialClass {
  // The standard-set contract, checked where the mistake is made: a vertex
  // stage that never mentions the matrices cannot place meshes, and with
  // shared params skipping undeclared names the omission would otherwise
  // surface as a silently untransformed render, not an error.
  for (let name of ["uModel", "uViewProj"]) {
    for (let source of opts.shadowVertex === undefined ? [opts.vertex] : [opts.vertex, opts.shadowVertex]) {
      if (!new RegExp("\\b" + name + "\\b").test(source)) {
        throw new Error(
          "shaderMaterial vertex stage must declare and use '" + name + "' (see the standard uniform set in @solidrt/3d's agents/materials.md)",
        )
      }
    }
  }
  let program: ProgramId | undefined
  let pipelines = new Map<string, RenderPipelineId>()
  // Attributes live in the vertex stage only, so unlike the uNormal scan
  // there is nothing to look for in the fragment source.
  let normalMatrix = /\buNormal\b/.test(opts.vertex) || /\buNormal\b/.test(opts.fragment)
  // The clamp side is the vertex stage's (Material.clampSide).
  let clampSide = /\buClampSide\b/.test(opts.vertex)
  // Skinning is a vertex-stage affair like the attributes; a source that
  // mentions uBones skins by the mesh's palette texture (Material.skinned).
  let skinned = /\buBones\b/.test(opts.vertex)
  // Morphing likewise: a source that mentions uMorphs walks the
  // geometry's packed targets (Material.morphed).
  let morphed = /\buMorphs\b/.test(opts.vertex)
  // The LOD cross-fade is a fragment-stage discard (Material.lodFade).
  let lodFade = /\buLodFade\b/.test(opts.fragment)
  // A source mentioning uLayers masks lights by the mesh's layers
  // (Material.layered); either stage may light, so both are scanned.
  let layered = /\buLayers\b/.test(opts.vertex) || /\buLayers\b/.test(opts.fragment)
  // The scene seeds uLayers itself as the mesh's int membership mask, so
  // a declaration of any other type would fail later at add() with an
  // error blaming the caller's own binding; named here instead.
  for (let source of [opts.vertex, opts.fragment]) {
    for (let decl of source.matchAll(/\buniform\s+(?:(?:lowp|mediump|highp)\s+)?(\w+)\s+uLayers\b/g)) {
      if (decl[1] !== "int") {
        throw new Error("shaderMaterial declares 'uLayers' as " + decl[1] + "; the name is reserved for the scene's int layer mask (declare it 'uniform int uLayers' or rename the uniform)")
      }
    }
  }
  // A source mentioning uEnv reflects the environment (Material.env; the
  // \b keeps uEnvIntensity and friends from matching, but ENVIRONMENT
  // always declares the sampler itself).
  let env = /\buEnv\b/.test(opts.fragment)
  let transparent = opts.transparent ?? (opts.blend !== undefined && opts.blend !== "none")
  let cutout = opts.cutout === true
  let depth = opts.depth ?? true
  let cull = opts.cull ?? "back"
  // An unknown format has no record stride: it would leave here intact,
  // make a NaN stride at the mesh, and fail as an arithmetic complaint
  // from createRecordMesh naming neither the attribute nor the format.
  // Checked where the name is written instead. Records are tightly
  // packed like geometry layouts; explicit strides and offsets are the
  // engine's, reachable through core's own pipeline API.
  for (let layout of opts.instanceBuffers ?? []) {
    if (layout.stepMode === "vertex") throw new Error("shaderMaterial instanceBuffers are instance-step by definition; drop stepMode")
    if (layout.arrayStride !== undefined || layout.attributes.some(a => a.offset !== undefined)) {
      throw new Error("shaderMaterial instanceBuffers are tightly packed records; drop arrayStride and offset")
    }
    for (let attr of layout.attributes) {
      if (!(attr.format in VERTEX_FORMATS)) {
        throw new Error("shaderMaterial unknown instance attribute format '" + String(attr.format) + "' for " + attr.name + " (expected " + Object.keys(VERTEX_FORMATS).join(", ") + ")")
      }
    }
  }
  // An empty list declares nothing - same as absent (the engine requires a
  // buffer exactly when a layout is declared).
  let instanceBuffers = opts.instanceBuffers?.length ? opts.instanceBuffers.map(b => ({ stepMode: "instance" as const, attributes: b.attributes.map(a => ({ ...a })) })) : undefined
  // The shadowVertex depth pass binds the instance buffers its stage reads
  // from - the record buffer always (a stage reading none of it cannot
  // place the instances, an error here), the style buffer only when the
  // stage names one of its attributes - and declares each bound buffer's
  // whole layout, since a buffer's stride is the record's (an unread
  // attribute in a bound buffer is inactive, like an extra geometry
  // channel).
  let shadowBuffers: VertexBufferLayout[] | undefined
  if (opts.shadowVertex !== undefined && instanceBuffers !== undefined) {
    let source = opts.shadowVertex
    let named = (a: VertexAttribute) => new RegExp("\\b" + a.name + "\\b").test(source)
    let read = instanceBuffers.map(b => b.attributes.some(named))
    if (!read[0]) throw new Error("shaderMaterial shadowVertex must read the first instance buffer's attributes, which place the instances")
    shadowBuffers = instanceBuffers.filter((_, i) => read[i])
  }
  // The shadowVertex depth material: one class and one shared instance,
  // built the first time a caster of this class meets a shadow view.
  let shadowClass: ShaderMaterialClass | undefined
  let classShadow: Material | undefined
  let shadowFor = (): Material | undefined => {
    if (opts.shadowVertex === undefined) return undefined
    if (classShadow === undefined) {
      shadowClass = shaderMaterialClass({
        vertex: opts.shadowVertex,
        fragment: (opts.header ?? true) ? SHADOW_DEPTH_FRAGMENT : SHADOW_DEPTH_COMPLETE,
        header: opts.header,
        cull: shadowCull(cull),
        instanceBuffers: shadowBuffers,
        label: (opts.label ?? "shader-material") + "-shadow",
      })
      classShadow = shadowClass.instance()
    }
    return classShadow
  }
  let programFor = (): ProgramId => {
    if (program === undefined) {
      let header = opts.header ?? true
      let vs = compileShader("vertex", opts.vertex, { header })
      let fs = compileShader("fragment", opts.fragment, { header })
      program = linkProgram(vs, fs, { label: opts.label })
      destroyShader(vs)
      destroyShader(fs)
    }
    return program
  }
  // What the program reads from the GEOMETRY: the engine's reflection of
  // the linked program minus the per-instance names (those come from the
  // instance buffers, declared on the pipeline after the layout).
  let attributes = (): VertexAttribute[] =>
    programAttributes(programFor()).filter(a => !instanceBuffers?.some(b => b.attributes.some(i => i.name === a.name)))
  let pipelineFor = (geometry: Geometry, topology: Topology): RenderPipelineId => {
    let key = geometryKey(geometry) + "|" + topology
    let pipeline = pipelines.get(key)
    if (pipeline === undefined) {
      // One vertex-step layout per geometry stream, the instance buffers
      // after them.
      pipeline = createRenderPipeline(programFor(), {
        buffers: [...geometryLayouts(geometry).map(attributes => ({ attributes })), ...(instanceBuffers ?? [])],
        depth,
        // depthWrite needs a depth buffer, so the transparent default
        // only applies when there is one.
        depthWrite: opts.depthWrite ?? (transparent && depth ? false : undefined),
        blend: opts.blend ?? (transparent ? "alpha" : undefined),
        cull,
        topology,
        label: opts.label,
      })
      pipelines.set(key, pipeline)
    }
    return pipeline
  }
  return {
    instance(inst = {}) {
      return {
        normalMatrix,
        clampSide,
        skinned,
        morphed,
        lodFade,
        layered,
        env,
        attributes,
        transparent,
        cutout,
        instanceBuffers,
        instanceStyle: opts.instanceStyle,
        pipeline: pipelineFor,
        params: inst.params ?? {},
        textures: inst.textures,
        // Lazy: the depth materials are shaderMaterialClass instances
        // themselves, so an eager variant would recurse into its own cache.
        get shadow() {
          return inst.shadow ?? shadowFor() ?? shadowVariant(cull, skinned, morphed)
        },
      }
    },
    dispose() {
      for (let pipeline of pipelines.values()) destroyRenderPipeline(pipeline)
      pipelines.clear()
      if (program !== undefined) {
        destroyProgram(program)
        program = undefined
      }
      if (shadowClass !== undefined) {
        shadowClass.dispose()
        shadowClass = undefined
        classShadow = undefined
      }
    },
  }
}

/**
 * A material from your own GLSL: the custom-look escape hatch, first-class
 * next to unlit. A class with a single instance - `shaderMaterialClass()`
 * is the form for one program with many parameterisations.
 *
 * The INSTANCE is the pipeline handle: two calls with identical sources
 * compile two pipelines - there is no dedupe by source value. Create one
 * per look at app scope, share it across meshes, and `dispose()` it if the
 * app is done with the look for good.
 */
export function shaderMaterial(opts: ShaderMaterialOptions): Material {
  let cls = shaderMaterialClass(opts)
  let material = cls.instance(opts)
  material.dispose = cls.dispose
  return material
}
