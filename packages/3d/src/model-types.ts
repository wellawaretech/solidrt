// The data vocabulary of a model: the plain records a parse of a source
// model (gltf.ts, at bake) and decodeModel (model-file.ts) produce and
// createModel consumes, and the one rule for how its materials sample its
// images. Pure, with no parser in it, so the runtime entry reaches these
// names without reaching the glTF parser.

import type { TextureKind } from "@solidrt/core/textures"

import type { Quat, Vec3 } from "./math.ts"
import type { Geometry } from "./geometry.ts"

/** What phong()/unlit() take from a glTF material. */
export type ModelMaterial = {
  name: string
  /** Straight [r, g, b, a] 0..1: glTF's LINEAR baseColorFactor encoded
   * to sRGB, what phong({ color }) takes. */
  color: [number, number, number, number]
  /** Index into ModelData.images (the base color texture), or null. */
  map: number | null
  /** glTF doubleSided; createModel's default material draws it with
   * `cull: "none"`. */
  doubleSided: boolean
  /** alphaMode BLEND; createModel's default material blends it. */
  transparent: boolean
  /** glTF alphaMode as written (default OPAQUE). MASK is a cutout:
   * createModel's default material draws it with `alphaTest: alphaCutoff`. */
  alphaMode: "OPAQUE" | "MASK" | "BLEND"
  /** glTF alphaCutoff (default 0.5); meaningful for MASK only. */
  alphaCutoff: number
  /** Index into ModelData.images (the tangent-space normal map), or null. */
  normalMap: number | null
  /** glTF normalTexture.scale (default 1); meaningful with normalMap. */
  normalScale: number
  /** glTF's linear emissiveFactor (default [0, 0, 0] = off) encoded to
   * sRGB, what phong({ emissive }) takes. */
  emissive: [number, number, number]
  /** KHR_materials_emissive_strength (default 1): phong's emissiveIntensity. */
  emissiveIntensity: number
  /** Index into ModelData.images (the emissive map), or null. */
  emissiveMap: number | null
  /** glTF metallicFactor (default 1): standard's metalness. */
  metalness: number
  /** glTF roughnessFactor (default 1): standard's roughness. */
  roughness: number
  /** Index into ModelData.images (glTF's ONE packed
   * metallicRoughnessTexture: green = roughness, blue = metalness), or
   * null; createModel hands it to `material` as both maps.metalnessMap
   * and maps.roughnessMap, standard's two channel-select options. */
  metalnessRoughnessMap: number | null
  /** The glTF material's `extras`, when it has any. */
  extras?: ModelExtras
}

/** Application data carried beside the model: a JSON object, glTF's
 * `extras` shape (Blender's custom properties export as it), what Three
 * surfaces as `userData` and Godot as node metadata. Present only when
 * non-empty. */
export type ModelExtras = Record<string, unknown>

/** One node of the model's retained hierarchy: a local TRS under `parent`
 * (an earlier index into ModelData.nodes, or null for a root). Parts and
 * - in rigged models - skin joints and animation tracks reference nodes
 * by index. */
export type ModelNode = {
  /** The glTF node's name (or `node<i>`). */
  name: string
  /** Index of the parent in ModelData.nodes (always lower - the table is
   * in pre-order), or null for a root node. */
  parent: number | null
  position: Vec3
  /** Unit quaternion [x, y, z, w]. */
  rotation: Quat
  scale: Vec3
  /** Present on a node whose mesh carries morph targets: the initial
   * weight per target (the node's own `weights`, else the mesh's, else
   * zeros), what the node's parts draw with until a clip or
   * setMorphWeights writes them. */
  weights?: number[]
  /** The glTF node's `extras`, when it has any. */
  extras?: ModelExtras
}

/** One drawable: a mesh node's primitive. Vertices are LOCAL to its
 * node - except a skinned part, whose vertices are in MODEL space at the
 * bind pose (the spec ignores a skinned node's transform; the skin
 * matrices place them). */
export type ModelPart = {
  /** The owning node's name; a node whose mesh has several primitives
   * numbers them `name#<k>`. */
  name: string
  /** Index into ModelData.nodes - the node whose world transform places
   * this part (unused for placement when `skin` is set). With
   * `placements` it is the FIRST placement. */
  node: number
  /** The further nodes (indices into ModelData.nodes) placing the SAME
   * geometry - a mesh several glTF nodes reference, or the instances of
   * EXT_mesh_gpu_instancing as synthesized children of the referencing
   * node. Present only when there is more than one placement; then the
   * part is a population (createModel draws it as one InstancedMesh, an
   * instance under every placement node) rather than a mesh per node.
   * Never on a skinned or morphed part, and a placement whose world
   * mirrors the first's (opposite determinant sign) is its own part,
   * since the baked winding cannot serve both. */
  placements?: number[]
  /** Index into ModelData.skins, or null. A skinned part's geometry has
   * the "skinned" layout (aJoints/aWeights after the base prefix). */
  skin: number | null
  /** The part's vertices and indices. The layout is the base prefix,
   * aJoints/aWeights for a rigged primitive, aColor for one with COLOR_0
   * (premultiplied linear), each channel in the file's own format when
   * the vertex vocabulary has it (a quantized uv, a byte color, u8/u16
   * joints) and float otherwise - except joints, an integer channel:
   * an off-spec float JOINTS_0 lands in uint16x4. Positions and normals
   * are always float.
   * The preset name ("base", "colored", "skinned") is used when the
   * list equals it. */
  geometry: Geometry
  /** Index into ModelData.materials. */
  material: number
  /** The glTF MESH's `extras`, when it has any (every primitive of the
   * mesh carries the same object). */
  extras?: ModelExtras
}

/** One skin: the joints (as node-table indices) and each joint's inverse
 * bind matrix - model space to joint space at the bind pose. The palette
 * a skinned draw needs is jointWorld x inverseBind per joint. */
export type ModelSkin = {
  /** Indices into ModelData.nodes, one per joint. */
  joints: number[]
  /** 16 floats per joint, column-major, in joint order. */
  inverseBind: Float32Array
  /** 6 floats per joint: the box, in the JOINT's space, of every vertex it
   * influences - the runtime culls a skinned part by the union of these
   * carried through the posed joints, so the box follows the animation
   * (Godot's and Unity's per-bone bounds). A joint influencing nothing
   * holds an inverted box (min > max). */
  jointBounds: Float32Array
}

/** One animated property of one node: baked key times and values. */
export type ModelChannel = {
  /** Index into ModelData.nodes. */
  node: number
  /** The node's local TRS, or "weights": the morph target weights of the
   * node's mesh (glTF's weights path). */
  path: "position" | "rotation" | "scale" | "weights"
  /** glTF's three: "step" holds each key, "linear" lerps (a rotation
   * slerps), "cubic" is CUBICSPLINE - a Hermite with per-key tangents. */
  interpolation: "step" | "linear" | "cubic"
  /** Key times in seconds, ascending. */
  times: Float32Array
  /** One element per key: 3 floats for position/scale, 4 (a quaternion)
   * for rotation, one per morph target for weights (`channelElements`
   * reads it off the data). "cubic" stores THREE elements per key -
   * in-tangent, value, out-tangent, in that order. */
  values: Float32Array
}

/** One named animation: baked channels over the model's nodes - what the
 * mixer plays and what animation-core will consume. */
/** A time marker on a clip (Unity's AnimationEvent, Unreal's notify,
 * Godot's marker), fired by the mixer as the player crosses `time`; with
 * a `duration` above 0 a window (Unreal's notify state) with a begin and
 * an end. `data` rides along to the event. A glTF carries them in the
 * animation's `extras.markers`. */
export type ModelMarker = {
  time: number
  name: string
  duration?: number
  data?: unknown
}

/** A named float track on a clip (Unreal's animation curves): sampled
 * and blended like the pose into the mixer's curves (`mixer.curve`),
 * bindable to an IK solver's weight. One value per key (three for
 * "cubic", the channel layout). A glTF carries them in the animation's
 * `extras.curves`. */
export type ModelCurve = {
  name: string
  interpolation?: ModelChannel["interpolation"]
  times: Float32Array
  values: Float32Array
}

export type ModelClip = {
  name: string
  /** Seconds: the largest key time over the channels. */
  duration: number
  channels: ModelChannel[]
  /** The clip's markers (none when absent). */
  markers?: ModelMarker[]
  /** The clip's float curves (none when absent). */
  curves?: ModelCurve[]
  /** @internal The core clip id once a mixer registered it; freed by
   * model.dispose. */
  _core?: number
  /** @internal Root-corrected core clips (travel pinned and/or height
   * rebased) by variant key, registered on first such play; freed by
   * model.dispose. */
  _coreVariants?: Map<string, number>
}

/** A model as plain data, no GPU resources. What the bake's parse
 * (parseGltf) and decodeModel produce and createModel consumes. */
export type ModelData = {
  /** The retained node hierarchy, pre-order (parents before children),
   * pruned to nodes with a part somewhere below them or an animation
   * channel targeting them. */
  nodes: ModelNode[]
  parts: ModelPart[]
  /** The skins the parts reference (empty for an unrigged model). */
  skins: ModelSkin[]
  /** The file's animations (empty when it has none). */
  clips: ModelClip[]
  materials: ModelMaterial[]
  /** The images the materials' maps index. */
  images: ModelImage[]
  /** The KTX2 images transcoded for this device, by image index (the
   * others absent): what `transcodeModelImages` adds and `createModel`
   * uploads in place of the file. Never in a file; a parse and
   * `decodeModel` leave it out. */
  textures?: (ModelTexture | undefined)[]
  /** World-space rest-pose [minX, minY, minZ, maxX, maxY, maxZ] over every
   * part - each part's local box through its node's composed transform, and
   * a skinned part's per-joint boxes through the joints' rest transforms
   * (where the skin places its vertices, armature scale included) - so it
   * is conservative (not vertex-tight) for parts under rotated nodes and
   * for skinned parts. */
  bounds: Float32Array
  /** The document's root `extras`, when it has any: app data authored
   * beside the model, or written by a bake of the app's own geometry. */
  extras?: ModelExtras
  /** Named binary sections for app data that does not belong in JSON (an
   * occupancy grid, a nav mesh, a collider set): a bake writes them, the
   * container stores each as its own 4-aligned block, and decodeModel
   * hands them back as views onto the file's bytes. glTF has no
   * counterpart; the bake's parse never fills it. */
  blobs?: Record<string, Uint8Array>
}

/** One image of a model: its file as it is, and what its source calls
 * it. */
export type ModelImage = {
  /** The encoded image file: PNG, JPEG or KTX2 bytes. */
  bytes: Uint8Array
  /** Its name in the document; without one the uri of its file, and
   * "image<i>" (its index in the document) for a nameless image embedded
   * there. Labels its texture, and is how an image embedded in a model
   * is told from the others (`solidrt.textures`). */
  name: string
  /** The file a parse read it from, as the document names it (still
   * percent-encoded), when it is a file of its own. Absent for an image
   * embedded in its document, and on everything read from the container,
   * which embeds its images. */
  uri?: string
}

/** How a model samples one of its images: what decides its color space
 * at upload and how it is compressed at bake. */
export type ModelImageUse = {
  /** A material samples it as color (base color, emissive): its texels
   * are sRGB-encoded, as glTF stores those. Every other map is linear. */
  srgb: boolean
  /** What its errors cost, which picks its codec at bake time (the kinds
   * of `solidrt.textures`): "normal" when any material samples it as a
   * normal map, else "color" when it is a color map, else "data". An
   * image several slots share takes the most demanding of them, and
   * stays sRGB if one of them is a color slot. */
  kind: TextureKind
}

/**
 * How the model's materials sample each of its images, by image index.
 * The one rule behind createModel's uploads and the bake's encodes, so a
 * baked image is sampled as the same image unbaked.
 */
export function modelImageUses(data: Pick<ModelData, "images" | "materials">): ModelImageUse[] {
  let uses: ModelImageUse[] = data.images.map(() => ({ srgb: false, kind: "data" }))
  let at = (index: number | null): ModelImageUse | undefined => (index === null ? undefined : uses[index])
  for (let m of data.materials) {
    for (let color of [at(m.map), at(m.emissiveMap)]) {
      if (color === undefined) continue
      color.srgb = true
      if (color.kind === "data") color.kind = "color"
    }
    let normal = at(m.normalMap)
    if (normal !== undefined) normal.kind = "normal"
  }
  return uses
}

/** A compressed texture ready to upload: the payload `createTexture`
 * takes at `format`, with the full mip chain when `mipmap`. The shape
 * `transcodeTexture` returns. */
export type ModelTexture = {
  data: Uint8Array
  width: number
  height: number
  format: "etc2-rgba8" | "etc2-rgba8-srgb" | "bc7-rgba8" | "bc7-rgba8-srgb" | "rgba8" | "rgba8-srgb"
  mipmap: boolean
}
