// The exported lighting GLSL: string constants an app composes into its
// own shaderMaterial sources with plain template literals - the same
// pieces the package's lit materials are built from (sceneSource is the
// whole scene in one set; the phong, standard and unlit programs are
// assembled from it), so a custom material never becomes second-class
// (no preprocessor, no include resolver; the policy is argued in
// okf/notes/3d-differentiators.md).
//
// The light-model functions are PURE: normals, view vectors, light
// directions, colors and exponents all arrive as arguments, so these
// constants pin nothing but function names. The LIT_VERTEX pair are the
// deliberate exception - they pin the standard varying interface
// (vWorldPos, vNormal, vUv, plus vColor on the colored variant) and
// consume the standard uniform set (uModel, uViewProj, uNormal);
// fragments written against those names compose with them directly. All directions are expected normalized;
// every function returns its raw term, weighting and color belong to the
// caller.

import type { CullMode, VertexAttribute } from "@solidrt/core/gpu"
// The glsl tag from core's GPU-free shaders module, so this module stays
// runtime-pure (no flux:gpu import: the tests and any bake-time tool run it
// headless on bare flux) and a production build strips its comments.
import { glsl } from "@solidrt/core/shaders"

/** The cap of the scene's light list (directional, spot and point nodes
 * alike; the hemisphere ambient is not in it) and of the stock lit fragments;
 * a custom fragment composes LIGHT_SLOTS and LIGHT_LOOKUP and loops to
 * `uLightCount`. A shader-source constant, so it is fixed for the app
 * (see okf/backlog/app-runtime-config.md). */
export const MAX_LIGHTS = 8

/** The most cascades one casting light splits its shadow into
 * (`shadow.cascades`, 1..MAX_CASCADES). */
export const MAX_CASCADES = 4

/** The shadow-map slot budget of the scene's shadow set: every casting
 * light claims consecutive slots, one per map (a directional light
 * `shadow.cascades`, a point light its six faces, a spot one), dealt in
 * light order, and a caster past the
 * budget throws at attach. Bounds `uShadowRect`/`uShadowMatrix` - its
 * own constant, NOT MAX_LIGHTS * MAX_CASCADES, so raising the light cap
 * does not size the fragment uniform budget for the worst case where
 * every light is a fully cascaded sun. */
export const MAX_SHADOW_MAPS = 8

/** The most taps the soft shadow kernel takes (the size of SHADOW's disc
 * table; the scene's quality tier sets the live counts up to it through
 * `uShadowSearchTaps` / `uShadowFilterTaps`). The `high` tier's filter
 * count. A power of two: the kernel masks its table index with it. */
export const MAX_SHADOW_TAPS = 32

// The Vogel disc the kernels draw from: MAX_SHADOW_TAPS points of a
// golden-angle spiral on the unit disc, as a GLSL constant table. Tap k of
// n is entry k scaled by sqrt(MAX / n), which is the n-tap spiral exactly
// (its radii are sqrt((k + 0.5) / n)), so one table serves every tier and
// the shader spends no sine, cosine or root per tap.
const GOLDEN_ANGLE = 2.39996323
const SHADOW_DISC_TABLE = Array.from({ length: MAX_SHADOW_TAPS }, (_, k) => {
  let r = Math.sqrt((k + 0.5) / MAX_SHADOW_TAPS)
  let a = k * GOLDEN_ANGLE
  return `vec2(${(r * Math.cos(a)).toFixed(6)}, ${(r * Math.sin(a)).toFixed(6)})`
}).join(", ")

/** The record layout an instanced mesh's material declares as its first
 * instance buffer (`shaderMaterialClass({ instanceBuffers: [{ attributes:
 * INSTANCE_MATRIX_ATTRIBUTES }] })`): the four vec4 columns of the
 * per-instance matrix the spatial core writes - the instance's placement
 * inside the mesh (createInstancedMesh, addInstance). Read them through
 * INSTANCE_MATRIX. An app's own per-instance values go in the second
 * instance buffer (the style record, see INSTANCE_COLOR_ATTRIBUTES). */
export const INSTANCE_MATRIX_ATTRIBUTES: VertexAttribute[] = [
  { name: "iModel0", format: "float32x4" },
  { name: "iModel1", format: "float32x4" },
  { name: "iModel2", format: "float32x4" },
  { name: "iModel3", format: "float32x4" },
]

/** The per-instance color the stock materials read with `instanceColors`
 * (`in vec4 iColor`, premultiplied linear like aColor, forwarded as
 * vColor): the second instance buffer's layout, so it is the instance's
 * STYLE record - app-owned, written with setInstanceStyle(instance, [r,
 * g, b, a]) - beside the core's matrix in the first. A custom class
 * declares it (or any style layout of its own) as its second instance
 * buffer; the stock materials start every instance at white. Stored as
 * half floats: 8 bytes per instance, and a linear color at 10-bit
 * mantissa precision shows none of the banding an 8-bit unorm would in
 * the darks. Three's instanceColor, Godot's MultiMesh instance color. */
export const INSTANCE_COLOR_ATTRIBUTES: VertexAttribute[] = [{ name: "iColor", format: "float16x4" }]

/**
 * The vertex-stage declarations over INSTANCE_MATRIX_ATTRIBUTES:
 * `instanceMatrix()` is the instance's placement inside the mesh, applied
 * under the mesh's own uModel (`uModel * instanceMatrix() * vec4(aPos,
 * 1.0)`, and `mat3(uNormal) * instanceNormalMatrix() * aNormal` for the
 * normal). `instanceNormalMatrix()` is Three's derivation: each column
 * divided by its squared length, which is the inverse-transpose of any
 * rotation-times-scale matrix, so it is exact for every instance and for
 * uniformly scaled groups between mesh and instance at no per-instance
 * data. The one case it misses is a sheared hierarchy - a non-uniformly
 * scaled group above a rotated instance; a stage that builds one writes
 * `transpose(inverse(mat3(instanceMatrix())))` instead (Godot's form).
 */
export const INSTANCE_MATRIX = glsl`
  in vec4 iModel0;
  in vec4 iModel1;
  in vec4 iModel2;
  in vec4 iModel3;
  mat4 instanceMatrix() {
    return mat4(iModel0, iModel1, iModel2, iModel3);
  }
  mat3 instanceNormalMatrix() {
    mat3 m = mat3(iModel0.xyz, iModel1.xyz, iModel2.xyz);
    return mat3(m[0] / dot(m[0], m[0]), m[1] / dot(m[1], m[1]), m[2] / dot(m[2], m[2]));
  }
`

/**
 * The standard lit vertex stage: clip position via uViewProj * uModel,
 * with world position, world normal (via `mat3(uNormal)`, correct under
 * non-uniform scale) and UV as varyings:
 *
 *   in vec3 vWorldPos; in vec3 vNormal; in vec2 vUv;
 *
 * Pair it with your own fragment; the view vector there is
 * `normalize(uCamPos - vWorldPos)`.
 */
/** The skinned-layout declarations a vertex stage splices in: the
 * aJoints (integer input, fed by the layout's uint8x4 or uint16x4 joint
 * channel) and aWeights channels, the `uBones` palette and `mat4
 * boneAt(uint)`.
 * The palette is a float texture, not a uniform array, so rig size is
 * bounded only by texture height (>= 2048 everywhere), never by the
 * vertex uniform budget: an rgba32f texture 4 texels wide, one row per
 * joint, each row the four columns of that joint's mat4 (the spatial
 * flush writes it from the bound joint nodes; createModel binds it per
 * skinned mesh). Pair with
 * SKIN_MATRIX in main(). */
export const SKIN_DECLS = glsl`
  in uvec4 aJoints;
  in vec4 aWeights;
  uniform sampler2D uBones;
  mat4 boneAt(uint j) {
    int row = int(j);
    return mat4(texelFetch(uBones, ivec2(0, row), 0), texelFetch(uBones, ivec2(1, row), 0),
      texelFetch(uBones, ivec2(2, row), 0), texelFetch(uBones, ivec2(3, row), 0));
  }
`
/** The linear-blend skin matrix, spliced into main() after SKIN_DECLS:
 * apply as `skin * vec4(aPos, 1.0)` before uModel. Bone-space normals go
 * through `mat3(skin)` - exact for rigid bones, the standard
 * approximation under bone scale. */
export const SKIN_MATRIX = glsl`
    mat4 skin = aWeights.x * boneAt(aJoints.x) + aWeights.y * boneAt(aJoints.y) +
      aWeights.z * boneAt(aJoints.z) + aWeights.w * boneAt(aJoints.w);
`

/** The morph-target declarations a vertex stage splices in: `uMorphs`,
 * the geometry's targets packed sparse by vertex (see MorphTargets in
 * geometry.ts: a header texel per vertex, then two-texel entries), laid
 * into rows of `uMorphWidth` texels; `uMorphWeights`, the weights texture
 * (four weights per texel, one row per weights owner - the spatial core
 * writes it from the node's register), read at row `uMorphRow +
 * gl_InstanceID`: a plain mesh's one row, or on an instanced mesh the
 * instance's own row, its record slot (the population's texture has a
 * row per slot), so every copy morphs by its own weights with no
 * per-record data. Pair with MORPH_APPLY in main(). The geometry's GPU
 * buffers bind uMorphs, the mesh's morph owner (the population, when
 * instanced) binds uMorphWeights and the two ints. */
export const MORPH_DECLS = glsl`
  uniform sampler2D uMorphs;
  uniform sampler2D uMorphWeights;
  uniform int uMorphWidth;
  uniform int uMorphRow;
  vec4 morphTexel(int i) {
    return texelFetch(uMorphs, ivec2(i % uMorphWidth, i / uMorphWidth), 0);
  }
  float morphWeight(int t) {
    vec4 four = texelFetch(uMorphWeights, ivec2(t >> 2, uMorphRow + gl_InstanceID), 0);
    int c = t & 3;
    return c == 0 ? four.x : c == 1 ? four.y : c == 2 ? four.z : four.w;
  }
`
/** The morph displacement, spliced into main() after MORPH_DECLS: walks
 * this vertex's entries (gl_VertexID indexes the headers) and leaves
 * `vec3 morphPos` and `vec3 morphNormal`, the base channels plus each
 * target's delta times its weight - apply the skin matrix (when any) and
 * uModel to THESE. Zero-weight targets still cost their fetches; a
 * vertex no target moves costs one. The normal form needs `aNormal`;
 * MORPH_APPLY_POSITION is the same walk for a stage without one. */
export const MORPH_APPLY = morphApply(true)
export const MORPH_APPLY_POSITION = morphApply(false)

function morphApply(normals: boolean): string {
  return glsl`
    vec3 morphPos = aPos;
    ${normals ? "vec3 morphNormal = aNormal;" : ""}
    {
      vec4 morphHead = morphTexel(gl_VertexID);
      int morphAt = int(morphHead.x);
      int morphCount = int(morphHead.y);
      for (int k = 0; k < morphCount; k++) {
        vec4 entry = morphTexel(morphAt + 2 * k);
        float w = morphWeight(int(entry.x));
        morphPos += w * entry.yzw;
        ${normals ? "morphNormal += w * morphTexel(morphAt + 2 * k + 1).xyz;" : ""}
      }
    }
`
}

// The per-instance placement, spliced into a vertex stage's position and
// normal math for an instanced material: the morph (when any) and then
// the skin (when any) first, then the instance's matrix inside the mesh,
// then uModel - so a skinned instanced fleet poses every copy by the one
// shared palette and places each by its own record.
function instancedPosition(skinned: boolean, instanced: boolean, morphed = false): string {
  let base = morphed ? "morphPos" : "aPos"
  let local = skinned ? `(skin * vec4(${base}, 1.0))` : `vec4(${base}, 1.0)`
  return instanced ? `uModel * (instanceMatrix() * ${local})` : `uModel * ${local}`
}
function instancedNormal(skinned: boolean, instanced: boolean, morphed = false): string {
  let base = morphed ? "morphNormal" : "aNormal"
  let local = skinned ? `(mat3(skin) * ${base})` : base
  return instanced ? `mat3(uNormal) * (instanceNormalMatrix() * ${local})` : `mat3(uNormal) * ${local}`
}

// The one lit vertex template: the base prefix always, aColor and
// aUV2 only when the fragment reads them (an `in` the source mentions
// makes the material require that channel, so the blocks must be absent,
// not inactive), the skin blocks only for a skinned material (they make
// it require the "skinned" layout the same way), the instance matrix
// and color only for an instanced one. vColor carries the vertex color,
// the instance color, or their product. LIT_VERTEX / LIT_VERTEX_COLORED
// are its two named forms; litVertex(o) picks per option set.
function litVertexSource(colored: boolean, uv2: boolean, skinned: boolean, instanced: boolean, instanceColors: boolean, morphed = false): string {
  let color = colored && instanceColors ? "aColor * iColor" : colored ? "aColor" : instanceColors ? "iColor" : ""
  return glsl`
  in vec3 aPos;
  in vec3 aNormal;
  in vec2 aUV;
  ${colored ? "in vec4 aColor;" : ""}
  ${uv2 ? "in vec2 aUV2;" : ""}
  ${morphed ? MORPH_DECLS : ""}
  ${skinned ? SKIN_DECLS : ""}
  ${instanced ? INSTANCE_MATRIX : ""}
  ${instanceColors ? "in vec4 iColor;" : ""}
  uniform mat4 uModel;
  uniform mat4 uViewProj;
  uniform mat4 uNormal;
  out vec3 vWorldPos;
  out vec3 vNormal;
  out vec2 vUv;
  ${color ? "out vec4 vColor;" : ""}
  ${uv2 ? "out vec2 vUv2;" : ""}

  void main() {
    ${morphed ? MORPH_APPLY : ""}
    ${skinned ? SKIN_MATRIX : ""}
    vec4 world = ${instancedPosition(skinned, instanced, morphed)};
    gl_Position = uViewProj * world;
    vWorldPos = world.xyz;
    vNormal = ${instancedNormal(skinned, instanced, morphed)};
    vUv = aUV;
    ${color ? `vColor = ${color};` : ""}
    ${uv2 ? "vUv2 = aUV2;" : ""}
  }
`
}

export const LIT_VERTEX = litVertexSource(false, false, false, false, false)

/**
 * LIT_VERTEX for "colored"-layout geometry: the same interface plus the
 * per-vertex aColor vec4 forwarded raw as `in vec4 vColor` - what it means
 * (a tint, baked AO in one channel, anything) is the fragment's business.
 * Using this constant makes the material read aColor (shaderMaterial
 * collects the vertex stage's `in` declarations), so its meshes need
 * geometry carrying that channel - withColors() - or add() throws.
 */
export const LIT_VERTEX_COLORED = litVertexSource(true, false, false, false, false)

/** `vec3 hemisphere(vec3 n, vec3 sky, vec3 ground)` - ambient from a
 * sky/ground gradient by the normal's vertical tilt: sky straight up,
 * ground bounce straight down. */
export const HEMISPHERE = glsl`
  vec3 hemisphere(vec3 n, vec3 sky, vec3 ground) {
    return mix(ground, sky, n.y * 0.5 + 0.5);
  }
`

/** `float lambert(vec3 n, vec3 l)` - the diffuse term for a directional
 * light pointing TOWARD the light (multiply by your light color). */
export const LAMBERT = glsl`
  float lambert(vec3 n, vec3 l) {
    return max(dot(n, l), 0.0);
  }
`

/** `float blinnSpecular(vec3 n, vec3 v, vec3 l, float shininess)` - the
 * Blinn-Phong highlight from the half vector between view and light;
 * shininess runs from wide matte sheen (~8) to tight mirror dot (~150). */
export const BLINN_SPECULAR = glsl`
  float blinnSpecular(vec3 n, vec3 v, vec3 l, float shininess) {
    return pow(max(dot(n, normalize(l + v)), 0.0), shininess);
  }
`

/** `float fresnel(vec3 n, vec3 v, float power)` - the grazing-angle rim
 * weight (1 at silhouettes, 0 face-on); typical power 3 to 5. */
export const FRESNEL = glsl`
  float fresnel(vec3 n, vec3 v, float power) {
    return pow(1.0 - max(dot(n, v), 0.0), power);
  }
`

/**
 * The metalness/roughness light model `standard` shades with (Three's
 * MeshStandardMaterial, Godot's StandardMaterial3D, Unity's Standard).
 * `vec3 ggxSpecular(n, v, l, f0, roughness)` is one light's specular
 * lobe - GGX distribution x height-correlated Smith visibility x Schlick
 * fresnel, times pi - for the caller to weight by `lambert(n, l)` and
 * the light color, the same convention the diffuse uses (a light of
 * intensity 1 lights a white diffuse surface to 1 face-on; Three's
 * lights are the same lobe with intensities a factor pi larger).
 * `roughness` is perceptual: alpha is its square, floored at
 * MIN_ROUGHNESS so a mirror keeps a lobe of finite width. `vec2
 * envBrdf(nv, roughness)` is the split-sum environment BRDF - the scale
 * and bias on f0 (`f0 * ab.x + ab.y`) that turns prefiltered radiance
 * into the specular image term - as Lazarov's analytic fit (Three's
 * DFGApprox, Godot's brdf_approx; no lookup texture). `DIELECTRIC_F0` is
 * a non-metal's face-on reflectance (0.04 in all three engines); a
 * metal's f0 is its base color. The pieces (`ggxDistribution(nh, a2)`,
 * `smithVisibility(nl, nv, a2)`, `schlickFresnel(f0, vh)`) are there for
 * a custom lobe. Defines PBR_PI, not PI, so a prelude's own PI stands.
 */
export const PBR = glsl`
  const float PBR_PI = 3.14159265;
  // Face-on reflectance of a dielectric (index of refraction about 1.5).
  const float DIELECTRIC_F0 = 0.04;
  // Floor on the perceptual roughness: alpha never reaches zero, so a
  // perfect mirror keeps a highlight of finite width (Three's clamp).
  const float MIN_ROUGHNESS = 0.0525;
  // Floor on the visibility denominator at grazing angles.
  const float VISIBILITY_MIN = 1e-5;
  // Schlick's approximation exponent.
  const float SCHLICK_POWER = 5.0;
  float ggxDistribution(float nh, float a2) {
    float d = nh * nh * (a2 - 1.0) + 1.0;
    return a2 / (PBR_PI * d * d);
  }
  float smithVisibility(float nl, float nv, float a2) {
    float gv = nl * sqrt(nv * nv * (1.0 - a2) + a2);
    float gl = nv * sqrt(nl * nl * (1.0 - a2) + a2);
    return 0.5 / max(gv + gl, VISIBILITY_MIN);
  }
  vec3 schlickFresnel(vec3 f0, float vh) {
    return f0 + (1.0 - f0) * pow(1.0 - vh, SCHLICK_POWER);
  }
  vec3 ggxSpecular(vec3 n, vec3 v, vec3 l, vec3 f0, float roughness) {
    vec3 h = normalize(l + v);
    float nl = max(dot(n, l), 0.0);
    float nv = max(dot(n, v), 0.0);
    float nh = max(dot(n, h), 0.0);
    float vh = max(dot(v, h), 0.0);
    float r = max(roughness, MIN_ROUGHNESS);
    float a2 = r * r * r * r;
    return schlickFresnel(f0, vh) * (ggxDistribution(nh, a2) * smithVisibility(nl, nv, a2) * PBR_PI);
  }
  // Lazarov's fit of the environment BRDF integral: the coefficients of
  // the two polynomials in roughness, and the grazing-angle exponent.
  vec2 envBrdf(float nv, float roughness) {
    const vec4 c0 = vec4(-1.0, -0.0275, -0.572, 0.022);
    const vec4 c1 = vec4(1.0, 0.0425, 1.04, -0.04);
    vec4 r = roughness * c0 + c1;
    float a004 = min(r.x * r.x, exp2(-9.28 * nv)) * r.x + r.y;
    return vec2(-1.04, 1.04) * a004 + r.zw;
  }
`

/**
 * The scene's light list as a receiving program declares it, written by
 * the scene (`uLightDir` and `uLightPos` core-driven, so a moving light
 * costs no JS): per light i to `uLightCount`, its `uLightType[i]`
 * (LIGHT_DIRECTIONAL | LIGHT_SPOT | LIGHT_POINT), `uLightDir[i]` (world
 * unit vector TOWARD a directional light; a spot's axis toward the
 * light; unused for a point), `uLightPos[i]` (a spot's or point's world
 * position; unused for a directional), `uLightColor[i]` (rgb, intensity
 * folded in), `uLightParams[i]` (cosInner, cosOuter, distance, decay
 * - the cone cosines a spot fades between, the falloff cutoff and
 * exponent a spot or point attenuates by; unused for a directional) and
 * `uLightMask[i]` (the light's `layers` filter bitmask, all bits by
 * default - lightVector skips a light whose mask misses the mesh's
 * `uLayers`, see LIGHT_LOOKUP).
 * Compose it before LIGHT_LOOKUP; the stock lit program is the shape.
 */
export const LIGHT_SLOTS = glsl`
  uniform int uLightCount;
  uniform int uLightType[${MAX_LIGHTS}];
  uniform vec3 uLightDir[${MAX_LIGHTS}];
  uniform vec3 uLightPos[${MAX_LIGHTS}];
  uniform vec3 uLightColor[${MAX_LIGHTS}];
  uniform vec4 uLightParams[${MAX_LIGHTS}];
  uniform int uLightMask[${MAX_LIGHTS}];
  const int LIGHT_DIRECTIONAL = 0;
  const int LIGHT_SPOT = 1;
  const int LIGHT_POINT = 2;
`

/**
 * The step from a light index to its incoming vector and strength, over
 * LIGHT_SLOTS (compose it first). `float lightVector(int i, vec3
 * worldPos, out vec3 l)` writes the unit vector from `worldPos` TOWARD
 * light i and returns its attenuation: 1 for a directional light; for a
 * spot or point, the windowed inverse falloff `1 / d^decay` faded to
 * zero at `distance` (0 = no cutoff; Three's punctual-light falloff), a
 * spot's additionally faded across its cone from cosInner to cosOuter.
 * Zero means the light cannot reach the fragment - skip its shadow
 * lookup and its terms (the stock lit program does exactly that).
 * The first test is the LAYER gate: a light whose `uLightMask[i]`
 * misses the mesh's `uLayers` (the per-entry membership bitmask the
 * scene seeds from `mesh.layers` and follows through setLayers) cannot
 * reach it at all - Unity's cullingMask, Godot's light_cull_mask. Both
 * operands are uniforms, so the branch is coherent per draw.
 */
export const LIGHT_LOOKUP = glsl`
  // Floors the falloff divisors so a fragment at the light's own
  // position stays finite (Three's punctual-light rule).
  const float FALLOFF_MIN = 0.01;

  uniform int uLayers;

  float lightVector(int i, vec3 worldPos, out vec3 l) {
    if ((uLightMask[i] & uLayers) == 0) {
      l = vec3(0.0);
      return 0.0;
    }
    if (uLightType[i] == LIGHT_DIRECTIONAL) {
      l = uLightDir[i];
      return 1.0;
    }
    vec3 dv = uLightPos[i] - worldPos;
    float d = length(dv);
    l = dv / max(d, FALLOFF_MIN);
    vec4 p = uLightParams[i];
    float atten = 1.0 / max(pow(d, p.w), FALLOFF_MIN);
    if (p.z > 0.0) {
      float win = clamp(1.0 - pow(d / p.z, 4.0), 0.0, 1.0);
      atten *= win * win;
    }
    if (uLightType[i] == LIGHT_SPOT) {
      atten *= smoothstep(p.y, p.x, dot(l, uLightDir[i]));
    }
    return atten;
  }
`

/**
 * `vec3 perturbNormal(vec3 n, vec3 worldPos, vec2 uv)` - the surface
 * normal bent by a tangent-space normal map (`uniform sampler2D
 * uNormalMap`, OpenGL-style +Y as glTF mandates, `uniform float
 * uNormalScale` weighting the bend). The tangent frame is built per
 * fragment from screen-space derivatives of worldPos and uv (Three's
 * untangented path, Schuler's cotangent frame), so it works on ANY
 * UV-mapped geometry with no tangent attribute; the trade is mild seams
 * on mirrored UVs, the case a real aTangent layout would fix. Needs no
 * varying of its own - pass the same worldPos and uv the caller lights
 * and samples with. `n` must be normalized and already facing the viewer
 * (flip back faces before calling).
 */
export const NORMAL_MAP = glsl`
  uniform sampler2D uNormalMap;
  uniform float uNormalScale;
  // NORMAL_MAP_EPS floors the tangent frame's magnitude so a face with
  // no UV variation (degenerate derivatives) yields the geometric normal
  // instead of a NaN.
  const float NORMAL_MAP_EPS = 1e-20;
  vec3 perturbNormal(vec3 n, vec3 worldPos, vec2 uv) {
    vec3 mapN = texture(uNormalMap, uv).xyz * 2.0 - 1.0;
    mapN.xy *= uNormalScale;
    vec3 dp1 = dFdx(worldPos);
    vec3 dp2 = dFdy(worldPos);
    vec2 duv1 = dFdx(uv);
    vec2 duv2 = dFdy(uv);
    vec3 dp2perp = cross(dp2, n);
    vec3 dp1perp = cross(n, dp1);
    vec3 t = dp2perp * duv1.x + dp1perp * duv2.x;
    vec3 b = dp2perp * duv1.y + dp1perp * duv2.y;
    float invMax = inversesqrt(max(max(dot(t, t), dot(b, b)), NORMAL_MAP_EPS));
    return normalize(mat3(t * invMax, b * invMax, n) * mapN);
  }
`

/**
 * The scene's fog (`scene.setFog`): the uniform set it writes - `uFogColor`,
 * the linear band `uFogNear` / `uFogInv` (1 / (far - near)), the exp2
 * `uFogDensity`, and the height attenuation `uFogHeight` /
 * `uFogHeightFalloff`; the form not in use is 0, a fogless scene writes
 * every rate 0, so the factor is 0 with no branch and no enable flag -
 * plus `vec3 fog(vec3 rgb, float alpha, vec3 worldPos, vec3 camPos)`: the
 * factor by the RADIAL distance from the camera (the larger of the two
 * forms), thinned by `exp(-(y - height) * falloff)` above the fog height
 * (an absolute height: `worldPos` is origin-relative, so the function
 * adds `uOrigin.y` back, which the program must declare - sceneSource
 * does),
 * mixing toward the fog color at the fragment's written alpha
 * (premultiplied output stays premultiplied). Compose it last, after the
 * alphaTest discard, with the alpha you are about to write:
 *
 *   fragColor = vec4(fog(rgb, a, vWorldPos, uCamPos), a);
 *
 * The standard materials compose exactly this; `fog: false` on one drops
 * it (a sky sphere, a far backdrop). The background is not fogged.
 *
 * An ADDITIVE blend (`blend: "add"`) must not fade toward the fog color
 * - a distant glow would brighten into a sky-colored halo - so it uses
 * `vec3 fogAdditive(vec3 rgb, vec3 worldPos, vec3 camPos)`, the same
 * factor fading toward black.
 *
 * Only what composes one of these is fogged: a shaderMaterial that does
 * not - and so every instanced mesh, whose material is always custom -
 * stays crisp in a fogged scene. The engine cannot inject it for you.
 */
export const FOG = glsl`
  uniform vec3 uFogColor;
  uniform float uFogNear;
  uniform float uFogInv;
  uniform float uFogDensity;
  uniform float uFogHeight;
  uniform float uFogHeightFalloff;
  vec3 fog(vec3 rgb, float alpha, vec3 worldPos, vec3 camPos) {
    float d = distance(worldPos, camPos);
    float linear = clamp((d - uFogNear) * uFogInv, 0.0, 1.0);
    float dd = d * uFogDensity;
    float exp2 = 1.0 - exp(-dd * dd);
    float h = exp(-max(worldPos.y + uOrigin.y - uFogHeight, 0.0) * uFogHeightFalloff);
    return mix(rgb, uFogColor * alpha, max(linear, exp2) * h);
  }
  vec3 fogAdditive(vec3 rgb, vec3 worldPos, vec3 camPos) {
    return fog(rgb, 0.0, worldPos, camPos);
  }
`

/**
 * The sRGB transfer functions (IEC 61966-2-1): `vec3 srgbToLinear(vec3)`
 * and `vec3 linearToSrgb(vec3)`, clamped at zero. An "rgba8-srgb" texture
 * decodes in hardware and needs neither; these serve pixels a format
 * cannot tag (a render target sampled as a map) and the output stage.
 * RESOLVE includes this set - never compose both.
 */
export const SRGB = glsl`
  vec3 srgbToLinear(vec3 c) {
    c = max(c, vec3(0.0));
    return mix(c / 12.92, pow((c + 0.055) / 1.055, vec3(2.4)), step(0.04045, c));
  }
  vec3 linearToSrgb(vec3 c) {
    c = max(c, vec3(0.0));
    return mix(c * 12.92, 1.055 * pow(c, vec3(1.0 / 2.4)) - 0.055, step(0.0031308, c));
  }
`

/**
 * The buffer's blend space (SceneOptions.blendSpace): `uBlendSpace` is 0
 * in a linear-light scene (the default; every scene writes it, since a
 * shared program's uniform keeps the last drawn value across targets)
 * and 1 in a display-space one, where the buffer holds sRGB-encoded
 * display pixels and BLENDING runs on encoded values - what a capture
 * trained against sRGB compositing expects. `vec3 blendSpaceOutput(vec3
 * rgb, float alpha)` is the branch a buffer-writing fragment ends with:
 * premultiplied linear in, and out either the same value (linear scene)
 * or the un-premultiplied color clamped, encoded and re-premultiplied
 * (display scene). Every stock fragment composes it through sceneOutput
 * (and the skybox on its own); a CUSTOM fragment written for a
 * display-space scene must end with it too, or its output blends in the
 * wrong space. The encode carries its own name (not SRGB's
 * linearToSrgb) so composing this set never collides with a fragment
 * that also composes SRGB.
 */
export const BLEND_SPACE = glsl`
  uniform float uBlendSpace;
  vec3 blendSpaceEncode(vec3 c) {
    c = clamp(c, 0.0, 1.0);
    return mix(c * 12.92, 1.055 * pow(c, vec3(1.0 / 2.4)) - 0.055, step(0.0031308, c));
  }
  vec3 blendSpaceOutput(vec3 rgb, float alpha) {
    if (uBlendSpace < 0.5) return rgb;
    vec3 c = alpha > 0.0 ? rgb / alpha : rgb;
    return blendSpaceEncode(c) * alpha;
  }
`

/**
 * The LOD cross-fade: `uLodFade` is (threshold, side) - the scene writes
 * the band position of the level this entry draws (see createLod's
 * `fade`), `[1, 1]` when solid. Inside a band the nearer level keeps the
 * fragments whose screen hash falls below the threshold (side 1) and the
 * farther level the rest (side -1): a partition, so nothing draws twice
 * and nothing is missed. Call `lodFade()` first thing in main. Every
 * stock fragment composes it; a custom class that declares `uLodFade`
 * opts in (the scene detects the name, like uNormal).
 */
export const LOD_FADE = glsl`
  uniform vec2 uLodFade;
  // Interleaved gradient noise (Jimenez 2014): a screen-position hash
  // whose pattern stays put as the band moves, so the dissolve reads as
  // a steady grain rather than a crawl.
  float lodHash(vec2 p) {
    return fract(52.9829189 * fract(dot(p, vec2(0.06711056, 0.00583715))));
  }
  void lodFade() {
    if (uLodFade.x < 1.0) {
      if ((lodHash(gl_FragCoord.xy) - uLodFade.x) * uLodFade.y >= 0.0) discard;
    }
  }
`

/**
 * The resolve set: the display stage of a target, run ONCE per pixel by
 * the resolve pass that turns a scene buffer (premultiplied linear light,
 * half float where the device renders it) into the displayed rgba8
 * pixels. `vec4 resolveColor(vec3 rgb, float alpha)` takes a buffer
 * texel, applies the scene's exposure and tone mapping (`uniform float
 * uExposure`; `uniform float uToneMapping`, 0 none, 1 ACES, 2 AgX, 3
 * Neutral - the shared params scene.setExposure / setToneMapping
 * write), clamps, encodes to
 * sRGB with an ordered dither against 8-bit banding, and returns the
 * premultiplied pixel. It un-premultiplies inside so the encode is exact
 * at partial alpha. A custom resolve (SceneOptions.resolve) gets this set
 * declared and ends with it; a scene fragment never composes it - a
 * fragment writes linear light (see sceneOutput). Includes SRGB.
 */
export const RESOLVE = glsl`
  uniform float uExposure;
  uniform float uToneMapping;
  ${SRGB}
  // Stephen Hill's fit of the ACES RRT and ODT (Three's ACESFilmic, Godot's
  // ACES): the matrices between sRGB and the fit's working space, and the
  // exposure scale that puts middle gray where the reference does.
  const float ACES_EXPOSURE_SCALE = 1.0 / 0.6;
  const mat3 ACES_INPUT = mat3(
    0.59719, 0.07600, 0.02840,
    0.35458, 0.90834, 0.13383,
    0.04823, 0.01566, 0.83777);
  const mat3 ACES_OUTPUT = mat3(
    1.60475, -0.10208, -0.00327,
    -0.53108, 1.10813, -0.07276,
    -0.07367, -0.00605, 1.07602);
  vec3 acesFit(vec3 v) {
    vec3 a = v * (v + 0.0245786) - 0.000090537;
    vec3 b = v * (0.983729 * v + 0.4329510) + 0.238081;
    return a / b;
  }
  vec3 acesToneMap(vec3 c) {
    c = ACES_INPUT * (c * ACES_EXPOSURE_SCALE);
    c = acesFit(c);
    return clamp(ACES_OUTPUT * c, 0.0, 1.0);
  }
  // AgX (Blender's, through Filament and Three's AgXToneMapping): rec
  // 2020 primaries in, an inset toward gray, log2 encoding over the
  // scene's dynamic range, the sigmoid, the outset, back to sRGB
  // primaries. The 6th-order fit of the sigmoid is the iolite
  // approximation Three ships.
  const mat3 AGX_SRGB_TO_REC2020 = mat3(
    0.6274, 0.0691, 0.0164,
    0.3293, 0.9195, 0.0880,
    0.0433, 0.0113, 0.8956);
  const mat3 AGX_REC2020_TO_SRGB = mat3(
    1.6605, -0.1246, -0.0182,
    -0.5876, 1.1329, -0.1006,
    -0.0728, -0.0083, 1.1187);
  const mat3 AGX_INSET = mat3(
    0.856627153315983, 0.137318972929847, 0.11189821299995,
    0.0951212405381588, 0.761241990602591, 0.0767994186031903,
    0.0482516061458583, 0.101439036467562, 0.811302368396859);
  const mat3 AGX_OUTSET = mat3(
    1.1271005818144368, -0.1413297634984383, -0.14132976349843826,
    -0.11060664309660323, 1.157823702216272, -0.11060664309660294,
    -0.016493938717834573, -0.016493938717834257, 1.2519364065950405);
  // log2 of middle gray (0.18) at the range's ends, 10 stops below and
  // 6.5 above.
  const float AGX_MIN_EV = -12.47393;
  const float AGX_MAX_EV = 4.026069;
  // The encoded value's display gamma before the primaries go back.
  const float AGX_GAMMA = 2.2;
  vec3 agxSigmoid(vec3 x) {
    vec3 x2 = x * x;
    vec3 x4 = x2 * x2;
    return 15.5 * x4 * x2 - 40.14 * x4 * x + 31.96 * x4 - 6.868 * x2 * x + 0.4298 * x2 + 0.1191 * x - 0.00232;
  }
  vec3 agxToneMap(vec3 c) {
    c = AGX_INSET * (AGX_SRGB_TO_REC2020 * c);
    c = log2(max(c, vec3(1e-10)));
    c = clamp((c - AGX_MIN_EV) / (AGX_MAX_EV - AGX_MIN_EV), 0.0, 1.0);
    c = AGX_OUTSET * agxSigmoid(c);
    c = pow(max(c, vec3(0.0)), vec3(AGX_GAMMA));
    return clamp(AGX_REC2020_TO_SRGB * c, 0.0, 1.0);
  }
  // Khronos PBR Neutral (Three's NeutralToneMapping, Unity's Neutral):
  // hue-preserving, a black-level lift below a knee, then a soft peak
  // compression above START_COMPRESSION that desaturates toward white.
  const float NEUTRAL_START_COMPRESSION = 0.8 - 0.04;
  const float NEUTRAL_DESATURATION = 0.15;
  const float NEUTRAL_KNEE = 0.08;
  const float NEUTRAL_KNEE_CURVE = 6.25;
  const float NEUTRAL_OFFSET = 0.04;
  vec3 neutralToneMap(vec3 c) {
    float x = min(c.r, min(c.g, c.b));
    float offset = x < NEUTRAL_KNEE ? x - NEUTRAL_KNEE_CURVE * x * x : NEUTRAL_OFFSET;
    c -= offset;
    float peak = max(c.r, max(c.g, c.b));
    if (peak < NEUTRAL_START_COMPRESSION) return max(c, vec3(0.0));
    float d = 1.0 - NEUTRAL_START_COMPRESSION;
    float newPeak = 1.0 - d * d / (peak + d - NEUTRAL_START_COMPRESSION);
    c *= newPeak / peak;
    float g = 1.0 - 1.0 / (NEUTRAL_DESATURATION * (peak - newPeak) + 1.0);
    return clamp(mix(c, vec3(newPeak), g), 0.0, 1.0);
  }
  // Debanding: one 8-bit step of interleaved gradient noise (Jimenez
  // 2014) centered on zero, added to the encoded value before the target
  // quantizes it, so a slow gradient dithers instead of stepping.
  const float DITHER_STEP = 1.0 / 255.0;
  float resolveDither(vec2 p) {
    return fract(52.9829189 * fract(dot(p, vec2(0.06711056, 0.00583715)))) - 0.5;
  }
  vec4 resolveColor(vec3 rgb, float alpha) {
    vec3 c = alpha > 0.0 ? rgb / alpha : rgb;
    c *= uExposure;
    if (uToneMapping > 2.5) c = neutralToneMap(c);
    else if (uToneMapping > 1.5) c = agxToneMap(c);
    else if (uToneMapping > 0.5) c = acesToneMap(c);
    c = linearToSrgb(clamp(c, 0.0, 1.0));
    c += resolveDither(gl_FragCoord.xy) * DITHER_STEP;
    return vec4(c * alpha, alpha);
  }
`

/**
 * The default resolve fragment (SceneOptions.resolve when absent): one
 * sample of the scene buffer through resolveColor. The contract a custom
 * resolve gets: `vUV` (0..1, origin top-left), `iResolution`, `fragColor`,
 * `uniform sampler2D uScene` (the buffer, premultiplied linear) and the
 * RESOLVE set, all declared by the preamble; any name written through
 * scene.setParams (uExposure and uToneMapping among them) is readable.
 * Start a grade from this source and end in resolveColor.
 */
export const DEFAULT_RESOLVE = glsl`
  void main() {
    vec4 s = texture(uScene, vUV);
    fragColor = resolveColor(s.rgb, s.a);
  }
`

/**
 * The default resolve while the stock bloom is on (SceneOptions.bloom):
 * the buffer's texel plus the blurred excess the bloom chain rendered,
 * bound on the resolve target as `uniform sampler2D uBloom` with its
 * weight in `uniform float uBloomIntensity` - both declared by the
 * source, not the preamble. The glow is LIGHT over the pixel whatever it
 * covers: the alpha grows with the glow's brightness (a premultiplied
 * light layer), so it shows over a transparent backdrop - a view with no
 * clearColor composited over UI - and an opaque pixel is exactly the
 * sum. A custom resolve composes the stock bloom by declaring the same
 * two names and adding the term; start from this.
 */
export const BLOOM_RESOLVE = glsl`
  uniform sampler2D uBloom;
  uniform float uBloomIntensity;
  void main() {
    vec4 s = texture(uScene, vUV);
    vec3 glow = texture(uBloom, vUV).rgb * uBloomIntensity;
    float coverage = clamp(max(glow.r, max(glow.g, glow.b)), 0.0, 1.0);
    fragColor = resolveColor(s.rgb + glow, max(s.a, coverage));
  }
`

/**
 * The stock bloom's threshold pass (a shader texture over the buffer):
 * the texel's excess over `uniform float uThreshold` by its brightest
 * channel, so a colored highlight keeps its hue, black below it.
 */
export const BLOOM_THRESHOLD = glsl`
  uniform sampler2D uSource;
  uniform float uThreshold;
  void main() {
    vec4 s = texture(uSource, vUV);
    vec3 c = s.a > 0.0 ? s.rgb / s.a : s.rgb;
    float peak = max(max(c.r, c.g), c.b);
    float keep = max(peak - uThreshold, 0.0) / max(peak, 0.0001);
    fragColor = vec4(c * keep, 1.0);
  }
`

/**
 * The stock bloom's blur pass: a 9-tap gaussian along `uniform vec2
 * uDir` (one texel step on the given axis), run across then down per
 * round of the chain.
 */
export const BLOOM_BLUR = glsl`
  uniform sampler2D uSource;
  uniform vec2 uDir;
  const float WEIGHT[5] = float[5](0.2270270270, 0.1945945946, 0.1216216216, 0.0540540541, 0.0162162162);
  void main() {
    vec2 step = uDir / iResolution;
    vec3 sum = texture(uSource, vUV).rgb * WEIGHT[0];
    for (int i = 1; i < 5; i++) {
      vec2 o = step * float(i);
      sum += texture(uSource, vUV + o).rgb * WEIGHT[i];
      sum += texture(uSource, vUV - o).rgb * WEIGHT[i];
    }
    fragColor = vec4(sum, 1.0);
  }
`

/**
 * A resolve source as a shader-texture fragment of your own: `uniform
 * sampler2D uScene` and the RESOLVE set declared over `source` (default
 * DEFAULT_RESOLVE), the engine preamble supplying vUV, iResolution and
 * fragColor. The way an app resolves a buffer the library does not - the
 * atlas its tiled views (`into`) render linear light into:
 * `createShaderTexture(resolveFragment(), w, h, resolveParams(opts), {
 * textures: { uScene: atlas } })`. A shader target validates its params
 * strictly, so write both uExposure and uToneMapping (resolveParams does).
 */
export function resolveFragment(source: string = DEFAULT_RESOLVE): string {
  return "uniform sampler2D uScene;\n" + RESOLVE + "\n" + source
}

/**
 * The scene's environment as a reflecting program declares it: `uEnv`
 * (a samplerCube the scene binds on every receiving target - a 1x1 black
 * cube while no environment is set), `uEnvIntensity`, `uEnvRotation`
 * (the inverse of the environment's y turn, the skybox's convention) and
 * `uEnvOn` (0 with no environment, so the term contributes nothing
 * instead of reflecting black). `envRadiance(r, roughness)` samples the
 * environment along world direction `r` at a mip level from a perceptual
 * roughness - 0 the sharp base level, 1 the level whose faces are
 * ENV_ROUGH_FACE (4) texels wide, linear between (Godot's
 * `roughness * MAX_ROUGHNESS_LOD`; Unity's six LOD steps; Three maps
 * onto a 16-texel floor): the level a baked chain (`sol tool
 * 3d/environment`, loadEnvironment) convolves at that roughness, and a
 * generated chain merely box-filters - scaled by the intensity: the
 * prefiltered radiance of the split sum (`standard` multiplies it by PBR's
 * envBrdf); a cube uploaded without mipmaps stays sharp.
 * `envIrradiance(n)` is the diffuse face of it - the fully rough sample
 * along the normal, what Three (`getIBLIrradiance`) and Godot read for
 * the image-lit diffuse term; `standard` adds it to the hemisphere
 * ambient. `envReflection(n, v, shininess)`
 * is the Blinn-Phong face of it: the mirror direction (v toward the
 * camera) at roughness `sqrt(2 / (shininess + 2))`, so a wide sheen
 * reflects a blurred environment and a mirror dot a sharp one. `envWeight(n, v,
 * reflectivity)` is the Schlick fresnel weight: `reflectivity` face-on,
 * 1 at grazing, 0 with no environment. `phong` applies them as
 * `rgb = mix(rgb, envReflection(n, v, uShininess), envWeight(n, v,
 * uReflectivity))` - Three's MixOperation with a fresnel weight. Every
 * lookup is a plain `texture(uEnv, dir)` in world space: a cube map here
 * holds what a lookup returns (GL's own convention, as Godot and Unity
 * sample theirs), so there is no handedness flip and a Three shader
 * ported with `flipEnvMap` drops it.
 */
export const ENVIRONMENT = glsl`
  uniform samplerCube uEnv;
  uniform float uEnvIntensity;
  uniform mat4 uEnvRotation;
  uniform float uEnvOn;
  // Schlick's approximation exponent.
  const float ENV_SCHLICK_POWER = 5.0;
  // log2 of the face edge (4 texels) a roughness of 1 samples: the chain
  // is convolved down to it (environment-file.ts ENV_ROUGH_FACE), and the
  // levels below keep the sampler complete.
  const float ENV_ROUGH_FACE_LOG2 = 2.0;
  vec3 envRadiance(vec3 r, float roughness) {
    float roughLevel = max(log2(float(textureSize(uEnv, 0).x)) - ENV_ROUGH_FACE_LOG2, 0.0);
    return textureLod(uEnv, mat3(uEnvRotation) * r, roughness * roughLevel).rgb * uEnvIntensity;
  }
  vec3 envIrradiance(vec3 n) {
    return envRadiance(n, 1.0);
  }
  vec3 envReflection(vec3 n, vec3 v, float shininess) {
    return envRadiance(reflect(-v, n), sqrt(2.0 / (shininess + 2.0)));
  }
  float envWeight(vec3 n, vec3 v, float reflectivity) {
    float f = pow(1.0 - max(dot(n, v), 0.0), ENV_SCHLICK_POWER);
    return (reflectivity + (1.0 - reflectivity) * f) * uEnvOn;
  }
`

/**
 * The scene's shadow set as a receiving program declares it: ONE
 * `uShadowAtlas` (a `sampler2DShadow` - every casting light's depth map is
 * a tile of it, so N maps render as one pass; a cleared one-texel depth
 * map when nothing casts), a MAP slot
 * set of `MAX_SHADOW_MAPS` - `uShadowRect[M]` (map slot j's tile as x, y,
 * width, height in atlas 0..1 UV) and `uShadowMatrix[M]` (its light-space
 * viewProj) - and, per light index (the light list's, hemisphere
 * excluded), `uShadowFirst[N]` /
 * `uShadowCount[N]` (light i's maps are slots `first .. first + count - 1`;
 * count 0 = it does not cast; a box light has one map, a cascaded light
 * `shadow.cascades` of them tightest first, a point light six face maps
 * in +X, -X, +Y, -Y, +Z, -Z order), `uShadowBias[N]`,
 * `uShadowNormalBias[N]`, `uShadowRadius[N]` (the filter radius in map
 * texels, 1 = the one hardware tap; the floor under a sized light) and
 * `uShadowSize[N]` (the light's size: the tangent of half a directional
 * light's `angularSize`, a spot's or point's `sourceRadius` in world
 * units; 0 = a point source). The atlas binds a second time as the plain
 * `uShadowDepth` (raw depth at nearest, the blocker search's view of the
 * same texture), and every map slot carries `uShadowMetric[M]` (near,
 * far, texel, range: the map camera's planes in world units, the world
 * size of one of its texels - fixed for an orthographic map, per unit of
 * view depth for a perspective one - and far - near). The scene's
 * quality tier writes `uShadowSearchTaps` / `uShadowFilterTaps`, the
 * kernel's tap counts (0 = the hard tier: one tap for every light). The
 * scene binds and writes all of it on every
 * target a receiving material can draw into; a custom material composes
 * LIGHT_SLOTS, this, SHADOW, then SHADOW_LOOKUP (in that order - the
 * lookup reads the light type and position for a point light's face
 * select) and multiplies
 * light i's term by `lightShadow(i, worldPos, n)` - the stock lit program
 * is the shape. A
 * material that does not receive composes none of it, so it declares no
 * sampler for nothing.
 */
export const SHADOW_SLOTS = glsl`
  uniform sampler2DShadow uShadowAtlas;
  uniform sampler2D uShadowDepth;
  uniform vec4 uShadowRect[${MAX_SHADOW_MAPS}];
  uniform mat4 uShadowMatrix[${MAX_SHADOW_MAPS}];
  uniform vec4 uShadowMetric[${MAX_SHADOW_MAPS}];
  uniform int uShadowFirst[${MAX_LIGHTS}];
  uniform int uShadowCount[${MAX_LIGHTS}];
  uniform float uShadowBias[${MAX_LIGHTS}];
  uniform float uShadowNormalBias[${MAX_LIGHTS}];
  uniform float uShadowRadius[${MAX_LIGHTS}];
  uniform float uShadowSize[${MAX_LIGHTS}];
  uniform int uShadowSearchTaps;
  uniform int uShadowFilterTaps;
`

/**
 * The shadow lookup of one map, in steps. `vec3 shadowPoint(vec4 coord)`
 * takes a world point carried into a casting light's clip space by that
 * map's `uShadowMatrix[j]` to its map point: xy in 0..1 across the map,
 * z the depth to compare. `bool shadowInside(vec3 p)` is whether the map
 * has it at all (xy in 0..1, z not past the far plane) - the cascade
 * select. `float shadowSample(sampler2DShadow map, sampler2D depth,
 * mat4 m, vec4 rect, vec4 metric, bool perspective, vec4 coord, vec3 p,
 * vec3 n, float bias, float radius, float size, int searchTaps, int
 * filterTaps)` is the factor (1 lit, 0 shadowed) of a point the map has:
 * the map's two bindings (the comparison view and the raw depth view of
 * the same texture), its matrix, tile `rect` (x, y, width, height in the
 * atlas's 0..1 UV; `vec4(0, 0, 1, 1)` is a whole map), its
 * `uShadowMetric`, whether its camera is perspective (a spot's or
 * point's; a directional map is orthographic), the point's clip
 * coordinate and map point, the receiver normal, then the light's knobs
 * and the scene's tap counts.
 *
 * ONE kernel, three regimes. `radius` 1 without a `size` (or the hard
 * tier, `filterTaps` 0) is ONE comparison tap: the sampler compares
 * `p.z - bias` against the map in hardware (LEQUAL) and LINEAR-weights
 * the four neighbours' results, the 2x2 PCF a shader loop cannot match
 * (it weights the compare, not the depth). A `radius` above 1 is a disc
 * of `filterTaps` such taps spread over `radius` texels - a Vogel spiral
 * (even coverage at any count; a constant table, rotated per pixel by
 * interleaved gradient noise of `gl_FragCoord` through one matrix), so
 * the kernel never bands; the noise is the trade, as in Godot's soft
 * shadows. A `size` above 0 is contact
 * hardening (percentage-closer soft shadows): a search over the raw
 * depth of the occluders within the cone from the point to the light's
 * disc (its radius at the map's near plane, in texels, capped at
 * SHADOW_MAX_TEXELS - a cascade's far-back near plane always reaches the
 * cap), none found is lit, all found is umbra (the one tap), else the
 * penumbra's half width at the receiver from the mean blocker distance
 * times the light's size (over the blocker's distance for a perspective
 * map: similar triangles from a disc of radius `size`), in texels at the
 * receiver's depth, floored by `radius` and capped at SHADOW_MAX_TEXELS,
 * sets the disc's radius. So a contact is as hard as the one tap and a
 * far tip as wide as the light allows. Depths convert through `metric`:
 * an orthographic map's window depth is linear in its range, a
 * perspective map's is linearised with near and far. Every tap wider
 * than one compares against the RECEIVER PLANE's depth at its offset
 * (`shadowSlope`: the plane through the point with normal `n`, carried
 * into the map and linearised at `coord`, capped at SHADOW_SLOPE_MAX
 * per texel), so a wide kernel on a tilted receiver does not shadow
 * itself; `bias` and the caller's normal offset apply underneath. Taps
 * clamp to the tile inset by half a texel so the footprint never reads
 * a neighbouring map's tile. `gl_FragCoord` makes this chunk
 * fragment-only (which the comparison sampler made it in practice).
 * SHADOW_LOOKUP threads the scene's slots through it; a hand-rolled
 * program over one map passes its own. The engine binds the comparison
 * sampler wherever a program declares the uniform as sampler2DShadow
 * and the texture's own NEAREST state behind a plain `sampler2D`.
 */
export const SHADOW = glsl`
  // The widest kernel in map texels, search and filter alike: the cap on
  // softness. Past it the disc's taps sit too far apart for the tap
  // counts and the rotation noise shows; a blocker farther out is not
  // found, so a shadow edge wider than this stays hard.
  const float SHADOW_MAX_TEXELS = 8.0;
  // The cap on the receiver plane's depth gradient, window depth per
  // texel: a receiver seen edge-on by the light would otherwise bias its
  // taps across the whole map.
  const float SHADOW_SLOPE_MAX = 0.01;
  // The interleaved gradient noise constants that turn a fragment
  // position into the disc's rotation.
  const vec3 IGN = vec3(0.06711056, 0.00583715, 52.9829189);
  // The unit Vogel disc, MAX_SHADOW_TAPS taps (see SHADOW_DISC_TABLE).
  const vec2 SHADOW_DISC[${MAX_SHADOW_TAPS}] = vec2[${MAX_SHADOW_TAPS}](${SHADOW_DISC_TABLE});

  vec3 shadowPoint(vec4 coord) {
    return coord.xyz / coord.w * 0.5 + 0.5;
  }

  bool shadowInside(vec3 p) {
    return all(greaterThanEqual(p.xy, vec2(0.0))) && all(lessThanEqual(p, vec3(1.0)));
  }

  // Window depth to the map camera's view depth in world units.
  float shadowDepth(float z, vec4 metric, bool perspective) {
    if (!perspective) return metric.x + z * metric.w;
    float ndc = z * 2.0 - 1.0;
    return 2.0 * metric.x * metric.y / (metric.y + metric.x - ndc * (metric.y - metric.x));
  }

  // World units per map texel at view depth d.
  float shadowTexelWorld(float d, vec4 metric, bool perspective) {
    return perspective ? metric.z * d : metric.z;
  }

  float shadowRotation(vec2 fragCoord) {
    return 6.28318530 * fract(IGN.z * fract(dot(fragCoord, IGN.xy)));
  }

  // The disc's frame for one kernel: the table's first taps entries,
  // scaled to the n-tap spiral of radius texels and rotated by phi, as
  // one matrix applied per tap.
  mat2 shadowDisc(int taps, float phi, float radius) {
    float scale = radius * sqrt(float(${MAX_SHADOW_TAPS}) / float(taps));
    float c = cos(phi);
    float s = sin(phi);
    return mat2(c, s, -s, c) * scale;
  }

  // The receiver plane's depth change per texel step on the map, in x
  // and y: two tangents of the plane through the point with normal n,
  // carried into the map by m as directions and linearised at coord
  // (exact for an orthographic map), solved for the gradient.
  vec2 shadowSlope(mat4 m, vec4 coord, vec3 n, vec2 tileTexels) {
    vec3 axis = abs(n.x) < 0.9 ? vec3(1.0, 0.0, 0.0) : vec3(0.0, 1.0, 0.0);
    vec3 t1 = normalize(cross(n, axis));
    vec3 t2 = cross(n, t1);
    vec4 d1 = m * vec4(t1, 0.0);
    vec4 d2 = m * vec4(t2, 0.0);
    float w2 = coord.w * coord.w;
    vec3 e1 = (d1.xyz * coord.w - coord.xyz * d1.w) / w2;
    vec3 e2 = (d2.xyz * coord.w - coord.xyz * d2.w) / w2;
    vec2 u1 = e1.xy * 0.5 * tileTexels;
    vec2 u2 = e2.xy * 0.5 * tileTexels;
    float z1 = e1.z * 0.5;
    float z2 = e2.z * 0.5;
    float det = u1.x * u2.y - u1.y * u2.x;
    if (abs(det) < 1e-8) return vec2(0.0);
    vec2 s = vec2(z1 * u2.y - z2 * u1.y, u1.x * z2 - u2.x * z1) / det;
    float len = length(s);
    return len > SHADOW_SLOPE_MAX ? s * (SHADOW_SLOPE_MAX / len) : s;
  }

  // The mean window depth of the occluders within search texels of base
  // (a texel closer than the receiver plane at that tap) and how many
  // taps found one; 0 found means nothing shades the point.
  // The loops run to the tap-count UNIFORM itself, with the table index
  // masked to the table's length, and never to a bound the compiler can
  // cap (a constant, or min(taps, MAX)): a known cap gets both loops
  // unrolled to the table's full length with every iteration predicated,
  // and each pixel then pays all MAX taps twice per light whatever the
  // tier (measured on an Adreno 610: the tiers cost the same, twice the
  // medium tier's real cost). The scene's tiers never exceed the table.
  float shadowBlockers(sampler2D depth, vec2 base, vec2 lo, vec2 hi, vec2 texel, float z, vec2 slope,
                       float search, int taps, float phi, out int found) {
    mat2 disc = shadowDisc(taps, phi, search);
    float sum = 0.0;
    found = 0;
    for (int k = 0; k < taps; k++) {
      vec2 o = disc * SHADOW_DISC[k & ${MAX_SHADOW_TAPS - 1}];
      float d = texture(depth, clamp(base + o * texel, lo, hi)).r;
      if (d < z + dot(o, slope)) {
        sum += d;
        found++;
      }
    }
    return found > 0 ? sum / float(found) : 0.0;
  }

  // The compare filter: the mean of taps hardware taps on a disc of
  // radius texels, each against the receiver plane's depth at its offset.
  float shadowFilter(sampler2DShadow map, vec2 base, vec2 lo, vec2 hi, vec2 texel, float z, vec2 slope,
                     float radius, int taps, float phi) {
    mat2 disc = shadowDisc(taps, phi, radius);
    float sum = 0.0;
    for (int k = 0; k < taps; k++) {
      vec2 o = disc * SHADOW_DISC[k & ${MAX_SHADOW_TAPS - 1}];
      sum += texture(map, vec3(clamp(base + o * texel, lo, hi), z + dot(o, slope)));
    }
    return sum / float(taps);
  }

  float shadowSample(sampler2DShadow map, sampler2D depth, mat4 m, vec4 rect, vec4 metric, bool perspective,
                     vec4 coord, vec3 p, vec3 n, float bias, float radius, float size, int searchTaps, int filterTaps) {
    vec2 texel = 1.0 / vec2(textureSize(map, 0));
    vec2 lo = rect.xy + 0.5 * texel;
    vec2 hi = rect.xy + rect.zw - 0.5 * texel;
    vec2 base = rect.xy + p.xy * rect.zw;
    float z = p.z - bias;
    if (filterTaps == 0 || (radius <= 1.0 && size <= 0.0)) return texture(map, vec3(clamp(base, lo, hi), z));
    vec2 slope = shadowSlope(m, coord, n, rect.zw / texel);
    float phi = shadowRotation(gl_FragCoord.xy);
    float r = radius;
    if (size > 0.0) {
      // The search cone from the point toward the light's disc is widest
      // at the map's near plane; its radius there, in texels, bounds the
      // region whose occluders can soften this point.
      float receiver = shadowDepth(p.z, metric, perspective);
      float search = size * (receiver - metric.x) / (perspective ? receiver * shadowTexelWorld(metric.x, metric, true) : metric.z);
      search = min(search, SHADOW_MAX_TEXELS);
      if (search >= 1.0) {
        int found;
        float zb = shadowBlockers(depth, base, lo, hi, texel, z, slope, search, searchTaps, phi, found);
        if (found == 0) return 1.0;
        if (found == searchTaps) return texture(map, vec3(clamp(base, lo, hi), z));
        float blocker = shadowDepth(zb, metric, perspective);
        // The penumbra's half width at the receiver: the blocker-to-
        // receiver distance times the light's size, over the blocker's
        // distance for a perspective map, in texels at the receiver's
        // depth. Never above the search radius, so all found is umbra.
        float penumbra = size * (receiver - blocker) / (perspective ? blocker : 1.0) / shadowTexelWorld(receiver, metric, perspective);
        r = clamp(penumbra, radius, SHADOW_MAX_TEXELS);
      }
    }
    if (r <= 1.0) return texture(map, vec3(clamp(base, lo, hi), z));
    return shadowFilter(map, base, lo, hi, texel, z, slope, r, filterTaps, phi);
  }
`

/**
 * The step from a light index to its shadow factor, over LIGHT_SLOTS,
 * SHADOW_SLOTS and SHADOW (compose all three first - the light type and
 * position pick a point light's face map). `float lightShadow(int i,
 * vec3 worldPos, vec3 n)` is the one to call per light: 1 for a light
 * that does not cast, else the factor for `worldPos` pushed along its
 * normal `n` by `uShadowNormalBias[i]` (the acne knob to reach for
 * first). A point light's six face maps are selected directly: the
 * dominant axis of the light-to-point vector names the face (the slot
 * order +X, -X, +Y, -Y, +Z, -Z), one projection, one tap. Every other
 * light is looked up in the FIRST of its maps that has the point (a box
 * light has one; a cascaded light's maps come tightest first, so the
 * sharpest cascade that has the point wins and a point past the last is
 * lit) with that map's `uShadowMatrix[j]`, its tile and metric,
 * `uShadowBias[i]`, `uShadowRadius[i]` and `uShadowSize[i]`, perspective
 * for every light but a directional one (`float shadowAt(int j, vec4
 * coord, vec3 p, vec3 n, float bias, float radius, float size, bool
 * perspective)` is that one-map step over the slots). Inside the outer
 * SHADOW_BLEND of a map (in map 0..1
 * units, so 0.1 is its outer 10% on each side) the factor fades into
 * the next cascade's, so the hand-over is a band and not a seam; the
 * last map, a box light's only one, and any rim the next cascade does
 * not reach (the near side, at the camera's feet) have no band. A
 * penumbra is estimated in world units and converted per map, so it is
 * continuous across the band.
 * Position and normal are arguments, so no varying name is pinned and a
 * custom vertex stage composes freely; the normal also sets the receiver
 * plane the wide kernels bias against.
 */
export const SHADOW_LOOKUP = glsl`
  const float SHADOW_BLEND = 0.1;

  float shadowAt(int j, vec4 coord, vec3 p, vec3 n, float bias, float radius, float size, bool perspective) {
    return shadowSample(uShadowAtlas, uShadowDepth, uShadowMatrix[j], uShadowRect[j], uShadowMetric[j], perspective,
                        coord, p, n, bias, radius, size, uShadowSearchTaps, uShadowFilterTaps);
  }

  float lightShadow(int i, vec3 worldPos, vec3 n) {
    int count = uShadowCount[i];
    if (count == 0) return 1.0;
    vec4 w = vec4(worldPos + n * uShadowNormalBias[i], 1.0);
    float bias = uShadowBias[i];
    float radius = uShadowRadius[i];
    float size = uShadowSize[i];
    bool perspective = uLightType[i] != LIGHT_DIRECTIONAL;
    int first = uShadowFirst[i];
    // The maps to scan: a point light's one face by the dominant axis,
    // else the light's maps tightest first.
    int start = first;
    int last = first + count - 1;
    if (uLightType[i] == LIGHT_POINT) {
      // Six 90-degree face frusta partition every direction: the
      // dominant axis IS the face, so no scan and no behind-the-camera
      // projection (a perspective map's w flips sign there and xy can
      // land inside 0..1 spuriously).
      vec3 dv = worldPos - uLightPos[i];
      vec3 ad = abs(dv);
      int face;
      if (ad.x >= ad.y && ad.x >= ad.z) face = dv.x > 0.0 ? 0 : 1;
      else if (ad.y >= ad.z) face = dv.y > 0.0 ? 2 : 3;
      else face = dv.z > 0.0 ? 4 : 5;
      start = first + face;
      last = start;
    }
    // ONE call of the kernel: the first map that has the point is
    // sampled, and inside its outer SHADOW_BLEND band the scan goes on
    // to the next map, sampled through the same call and mixed in
    // (blend holds the weight from then on, -1 before). Inlined at three
    // sites (face, cascade, partner) the kernel outgrew an Adreno 610's
    // instruction cache and every pixel paid: the hard path alone ran
    // 115 ms a frame against 72 with one copy, the soft tiers two and a
    // half times their cost. A separate two-pass loop over the chosen
    // maps did not get there either: a counted one was unrolled into
    // two predicated copies, a dynamically indexed local array went to
    // scratch memory, and any state held across the call cost a third.
    float s = 1.0;
    float blend = -1.0;
    for (int j = start; j <= last; j++) {
      vec4 coord = uShadowMatrix[j] * w;
      vec3 p = shadowPoint(coord);
      if (!shadowInside(p)) {
        if (blend >= 0.0) break;
        continue;
      }
      float v = shadowAt(j, coord, p, n, bias, radius, size, perspective);
      if (blend >= 0.0) {
        s = mix(v, s, blend);
        break;
      }
      s = v;
      if (j == last) break;
      float edge = min(min(p.x, 1.0 - p.x), min(p.y, 1.0 - p.y));
      if (edge >= SHADOW_BLEND) break;
      blend = edge / SHADOW_BLEND;
    }
    return s;
  }
`

/**
 * The material defaults every Surface starts from (`surfaceOf`) and the
 * `phong`/`standard` options fall back to: one table, so a custom fragment
 * that builds its own Surface and a stock material agree on what
 * "unspecified" means.
 */
export const SURFACE_DEFAULTS = {
  /** Blinn-Phong highlight strength: none, pure diffuse. */
  specular: 0,
  /** Blinn-Phong exponent: a medium sheen. */
  shininess: 30,
  /** Environment mix weight face-on: none. */
  reflectivity: 0,
  /** A dielectric. */
  metalness: 0,
  /** Fully matte. */
  roughness: 1,
}

/**
 * What a material knows about a fragment, as one struct - the contract
 * between a surface description and the scene's shading (Godot's
 * fragment() outputs, URP's SurfaceData, Filament's MaterialInputs):
 *
 *   struct Surface {
 *     vec4 base;          // linear light, PREMULTIPLIED; alpha = coverage
 *     vec3 normal;        // unit, facing the viewer
 *     vec3 emissive;      // added after lighting, unlit by design, fogged
 *     vec3 ambient;       // extra irradiance (a light map), added to the diffuse sum
 *     float specular, shininess, reflectivity;   // the Blinn-Phong model (shadeBlinn)
 *     float metalness, roughness;                // the metalness/roughness model (shadePbr)
 *   };
 *
 * `Surface surfaceOf(vec4 base, vec3 normal)` fills the rest with
 * SURFACE_DEFAULTS (no emissive, no ambient), so a fragment sets only
 * what it means. One struct for both light models, as Godot and Unity
 * have it, so a `surface` function (phongFragment's slot) has one
 * signature whatever material it sits in; the model that shades reads
 * its own fields and ignores the other's. Included by sceneSource - never
 * compose both.
 */
export const SURFACE = glsl`
  struct Surface {
    vec4 base;
    vec3 normal;
    vec3 emissive;
    vec3 ambient;
    float specular;
    float shininess;
    float reflectivity;
    float metalness;
    float roughness;
  };
  const float SURFACE_SPECULAR = ${SURFACE_DEFAULTS.specular.toFixed(1)};
  const float SURFACE_SHININESS = ${SURFACE_DEFAULTS.shininess.toFixed(1)};
  const float SURFACE_REFLECTIVITY = ${SURFACE_DEFAULTS.reflectivity.toFixed(1)};
  const float SURFACE_METALNESS = ${SURFACE_DEFAULTS.metalness.toFixed(1)};
  const float SURFACE_ROUGHNESS = ${SURFACE_DEFAULTS.roughness.toFixed(1)};
  Surface surfaceOf(vec4 base, vec3 normal) {
    return Surface(base, normal, vec3(0.0), vec3(0.0), SURFACE_SPECULAR, SURFACE_SHININESS, SURFACE_REFLECTIVITY, SURFACE_METALNESS, SURFACE_ROUGHNESS);
  }
`

/**
 * What the scene set composes: every flag defaults to true, and each one
 * exists only because it changes a DECLARATION (a sampler the program
 * would otherwise bind for nothing, a uniform block it would otherwise
 * carry) - the light list itself is dynamic (uLightCount, uShadowCount),
 * so there is no per-light or per-effect variant to pick.
 */
export type SceneSourceOptions = {
  /** The light list, the hemisphere, the shade functions and sceneLight.
   * False is an unlit program: only sceneOutput remains (and Surface). */
  lights?: boolean
  /** Compose the shadow set and factor each light by it. False declares
   * no shadow sampler; every light is unshadowed. Needs `lights`. */
  receiveShadow?: boolean
  /** Compose ENVIRONMENT: shadeBlinn mixes the fresnel-weighted mirror
   * reflection in by `Surface.reflectivity`, shadePbr adds the image-lit
   * diffuse and the split-sum specular. False declares no environment
   * cube and shades with the lights alone. Needs `lights`. */
  env?: boolean
  /** Fog inside sceneOutput. False leaves the fog set out; "additive"
   * composes fogAdditive instead of fog, the form a `blend: "add"` draw
   * needs (it fades toward black, not the fog color). */
  fog?: boolean | "additive"
}

/**
 * The scene as a program declares it, in one set: everything a fragment
 * needs to be a citizen of the scene - lit by its lights, shadowed by its
 * casters, reflecting its environment and fogged like the stock
 * materials, because the stock materials are built from this very
 * source. It declares `uCamPos` and `uOrigin` (the target's render
 * origin: every position a program meets - vWorldPos, uCamPos, uLightPos
 * - is relative to it, and `vWorldPos + uOrigin` is the absolute world
 * for an effect that needs one), `uHemiSky` / `uHemiGround`, LIGHT_SLOTS
 * + LIGHT_LOOKUP, the SHADOW trio, the pure light functions (HEMISPHERE,
 * LAMBERT, BLINN_SPECULAR, PBR), ENVIRONMENT and FOG (per the flags),
 * SURFACE, and exports:
 *
 *   struct SceneLight { vec3 dir; vec3 color; };
 *   SceneLight sceneLight(int i, vec3 position, vec3 normal);
 *   vec3 shadeBlinn(Surface s, vec3 position);
 *   vec3 shadePbr(Surface s, vec3 position);
 *   vec4 sceneOutput(vec3 rgb, float alpha, vec3 position);
 *
 * `sceneLight` is light i seen from a world point: `dir` the unit vector
 * TOWARD it, `color` its rgb already attenuated (falloff, cone), layer
 * masked (a light whose `layers` misses the mesh's, see LIGHT_LOOKUP) and
 * shadowed - zero when it cannot reach the fragment, and then no shadow
 * tap was spent. It is the accessor a custom light model loops over to
 * `uLightCount` (URP's GetAdditionalLight, Godot's light() inputs), and
 * the one that makes a spot light impossible to render as a directional.
 *
 * The shade functions are the whole light loop of `phong` (Blinn-Phong)
 * and `standard` (GGX): hemisphere plus `Surface.ambient` plus every
 * light's diffuse and specular, the environment term, then the emissive,
 * returning linear PREMULTIPLIED rgb. A term added by hand after them is
 * multiplied by the surface's alpha, the premultiplied rule the functions
 * follow inside. The view vector is derived from `uCamPos` and
 * `position`, so no varying name is pinned: pass whatever your vertex
 * stage carries the world position in.
 *
 * `sceneOutput` is the tail every library fragment ends with: fog over
 * the premultiplied color, clamped at zero, then the blend-space branch
 * (BLEND_SPACE), and that is the pixel the scene buffer holds. In a
 * linear scene (the default) that is LINEAR light, unclamped above (a
 * sun disc of 40 stays 40 in a half-float buffer), and exposure, tone
 * mapping and the sRGB encode happen once per pixel in the target's
 * resolve pass (RESOLVE), never in a scene fragment. In a display-space
 * scene (SceneOptions.blendSpace) the tail encodes here instead, the
 * buffer holds display pixels and there is no resolve. A fragment that
 * writes fragColor directly follows the same contract: linear
 * premultiplied light in a linear scene, blendSpaceOutput's result in a
 * display-space one.
 *
 *   ${SCENE}
 *   void main() {
 *     Surface s = surfaceOf(vec4(albedo, 1.0), normalize(vNormal));
 *     s.specular = 0.4;
 *     fragColor = sceneOutput(shadeBlinn(s, vWorldPos), 1.0, vWorldPos);
 *   }
 *
 * `SCENE` is `sceneSource()` with every flag on; `sceneSource(flags)`
 * leaves the samplers a program does not need undeclared. A fragment that
 * composes this declares none of the sets it includes by itself.
 */
export function sceneSource(o: SceneSourceOptions = {}): string {
  let lights = o.lights !== false
  let receiveShadow = lights && o.receiveShadow !== false
  let env = lights && o.env !== false
  let fog = o.fog ?? true
  return glsl`
    ${SURFACE}
    uniform vec3 uOrigin;
    ${lights || fog ? "uniform vec3 uCamPos;" : ""}
    ${
      lights
        ? `uniform vec3 uHemiSky;
    uniform vec3 uHemiGround;
    uniform int uHemiMask;
    ${LIGHT_SLOTS}
    ${LIGHT_LOOKUP}`
        : ""
    }
    ${
      receiveShadow
        ? `${SHADOW_SLOTS}
    ${SHADOW}
    ${SHADOW_LOOKUP}`
        : ""
    }
    ${
      lights
        ? `${HEMISPHERE}
    ${LAMBERT}
    ${BLINN_SPECULAR}
    ${PBR}`
        : ""
    }
    ${env ? ENVIRONMENT : ""}
    ${fog ? FOG : ""}
    ${lights ? sceneShadeSource(receiveShadow, env) : ""}
    ${BLEND_SPACE}

    vec4 sceneOutput(vec3 rgb, float alpha, vec3 position) {
      ${fog === "additive" ? "rgb = fogAdditive(rgb, position, uCamPos);" : fog ? "rgb = fog(rgb, alpha, position, uCamPos);" : ""}
      return vec4(blendSpaceOutput(max(rgb, vec3(0.0)), alpha), alpha);
    }
  `
}

/** `sceneSource()` with every flag on. */
export const SCENE = sceneSource()

// The light accessor and the two shade functions, over the sets
// sceneSource composed before them. A light that cannot reach the point
// - out of falloff, outside its cone, or layer-masked off the mesh - is
// skipped whole (no shadow tap, no terms), the gate the stock lit
// program always had. The hemisphere masks the same way (uHemiMask).
function sceneShadeSource(receiveShadow: boolean, env: boolean): string {
  return glsl`
    struct SceneLight {
      vec3 dir;
      vec3 color;
    };

    SceneLight sceneLight(int i, vec3 position, vec3 normal) {
      SceneLight light;
      float a = lightVector(i, position, light.dir);
      ${receiveShadow ? "if (a > 0.0) a *= lightShadow(i, position, normal);" : ""}
      light.color = uLightColor[i] * a;
      return light;
    }

    vec3 shadeBlinn(Surface s, vec3 position) {
      vec3 n = s.normal;
      vec3 v = normalize(uCamPos - position);
      vec3 light = (uHemiMask & uLayers) != 0 ? hemisphere(n, uHemiSky, uHemiGround) : vec3(0.0);
      light += s.ambient;
      vec3 spec = vec3(0.0);
      for (int i = 0; i < ${MAX_LIGHTS}; i++) {
        if (i >= uLightCount) break;
        SceneLight l = sceneLight(i, position, n);
        if (all(equal(l.color, vec3(0.0)))) continue;
        light += l.color * lambert(n, l.dir);
        spec += l.color * blinnSpecular(n, v, l.dir, s.shininess);
      }
      vec3 rgb = s.base.rgb * light + spec * s.specular * s.base.a;
      ${env ? "rgb = mix(rgb, envReflection(n, v, s.shininess) * s.base.a, envWeight(n, v, s.reflectivity));" : ""}
      rgb += s.emissive * s.base.a;
      return rgb;
    }

    vec3 shadePbr(Surface s, vec3 position) {
      vec3 n = s.normal;
      vec3 v = normalize(uCamPos - position);
      vec3 diffuseColor = s.base.rgb * (1.0 - s.metalness);
      vec3 f0 = mix(vec3(DIELECTRIC_F0) * s.base.a, s.base.rgb, s.metalness);
      vec3 light = (uHemiMask & uLayers) != 0 ? hemisphere(n, uHemiSky, uHemiGround) : vec3(0.0);
      ${env ? "light += envIrradiance(n);" : ""}
      light += s.ambient;
      vec3 spec = vec3(0.0);
      for (int i = 0; i < ${MAX_LIGHTS}; i++) {
        if (i >= uLightCount) break;
        SceneLight l = sceneLight(i, position, n);
        if (all(equal(l.color, vec3(0.0)))) continue;
        float nl = lambert(n, l.dir);
        light += l.color * nl;
        spec += l.color * (nl * ggxSpecular(n, v, l.dir, f0, s.roughness));
      }
      vec3 rgb = diffuseColor * light + spec;
      ${
        env
          ? `vec2 ab = envBrdf(max(dot(n, v), 0.0), s.roughness);
      rgb += envRadiance(reflect(-v, n), s.roughness) * (f0 * ab.x + ab.y * s.base.a);`
          : ""
      }
      rgb += s.emissive * s.base.a;
      return rgb;
    }
  `
}

/**
 * The option set the lit program builders take: the flags that pick the
 * program - the same names and defaults as LitOptions, minus the values
 * (`map: true` says the fragment samples uMap, not which texture) - plus
 * two slots an app splices its own GLSL into.
 *
 * The slots are a typed contract, not named locals: `prelude` adds
 * declarations, `surface` is a function over the Surface struct (SURFACE)
 * the program fills before shading, so no local of the generated program
 * is part of the contract and restructuring it stays an internal change.
 * A slot can read the varyings (vWorldPos, vNormal, vUv, and vColor with
 * vertexColors), the uniforms the flags declare, and whatever `prelude`
 * declares; a uniform `prelude` declares is an ordinary per-entry param,
 * passed to instance() like uColor. Colors are linear light,
 * PREMULTIPLIED (the engine's pixel contract), `Surface.base` included.
 *
 * Reach past the slots - a different light model, a term added after the
 * shade - by composing a fragment from litVertex and the scene set
 * (sceneSource) the program itself is built from. Same import list, not a
 * lower tier.
 */
export type LitSourceOptions = {
  /** The fragment samples a `uniform sampler2D uMap`, tinted by uColor. */
  map?: boolean
  /** Multiply the base by the colored layout's per-vertex vColor; pairs
   * with LIT_VERTEX_COLORED (litVertex picks it). */
  vertexColors?: boolean
  /** Sample uMap by world position blended across the three axis planes,
   * at `uniform float uTriplanar` repeats per world unit, instead of by
   * UV. Needs `map`. */
  triplanar?: boolean
  /** Write the base alpha through and blend; opaque (the default) writes
   * alpha 1, so a leaked texel alpha cannot punch through it. */
  transparent?: boolean
  /** Compose the scene's shadow set and multiply each light's term by its
   * factor (default true). False declares no shadow sampler at all. */
  receiveShadow?: boolean
  /** Which faces the material's own pipeline drops (default "back"). The
   * fragment's business because a program that shows back faces lights
   * them with the normal flipped, else a double-sided leaf's back is
   * black. */
  cull?: CullMode
  /** Declare `uniform float uAlphaTest` and discard a fragment whose base
   * alpha falls below it (the cutoff is a per-entry uniform, so one
   * program serves every value). */
  alphaTest?: boolean
  /** Compose the scene's fog over the result (default true); "additive"
   * for a `blend: "add"` program, which fades toward black instead of the
   * fog color (see FOG). */
  fog?: boolean | "additive"
  /** Bend the lit normal by a tangent-space normal map (NORMAL_MAP:
   * `uniform sampler2D uNormalMap` scaled by `uniform float
   * uNormalScale`), sampled at the same uv as uMap. The frame comes from
   * screen-space derivatives - no tangent attribute. The cutout still
   * sees the geometric normal; the surface slot and the lighting see the
   * bent one. Not with `triplanar` (which samples by world position, not
   * uv). */
  normalMap?: boolean
  /** Add `uniform vec3 uEmissive` after the lighting terms - unlit by
   * design, shadow-proof, fogged like everything else. */
  emissive?: boolean
  /** `uniform sampler2D uEmissiveMap` multiplying uEmissive; implies
   * `emissive`. */
  emissiveMap?: boolean
  /** `uniform sampler2D uSpecularMap`: its RED channel scales uSpecular
   * per fragment (Three's specularMap - chrome and rubber on one mesh). */
  specularMap?: boolean
  /** Compose the scene's ENVIRONMENT and mix its mirror reflection in by
   * `uniform float uReflectivity` (the Schlick face-on weight), scaled
   * per fragment by uSpecularMap's red when `specularMap`. */
  env?: boolean
  /** Add a baked-light term: `uniform sampler2D uLightMap` times
   * `uniform float uLightMapIntensity`, sampled by the aUV2 channel and
   * ADDED to the light sum like the hemisphere term (a fully baked scene
   * runs with no lights at all). litVertex(o) then reads aUV2, so the
   * geometry must carry that channel. */
  lightMap?: boolean
  /** Declare `uniform vec4 uMapTransform` ([repeatU, repeatV, offsetU,
   * offsetV]) and sample every uv-driven map at `vUv * repeat + offset` -
   * ONE transform for the material's uv maps (Godot's uv1_offset/scale,
   * Unity's Tiling/Offset), deliberately not Three's per-texture
   * transform: a TextureId is a shared value whose sampling is
   * creation-time state. The shadow source transforms its cutout the
   * same way; lightMap's aUV2 is not transformed. Not with `triplanar`. */
  mapTransform?: boolean
  /** Skin positions and normals by the "skinned" layout's aJoints/
   * aWeights against the `uBones` palette texture (rgba32f, 4 texels
   * wide, one row per joint: model-local jointWorld x inverseBind -
   * the spatial flush writes it). The vertex stage then requires that layout
   * and something must bind `uBones`; the fragment is unchanged. */
  skinned?: boolean
  /** Displace positions and normals by the geometry's morph targets
   * (MORPH_DECLS and MORPH_APPLY, before the skin): the vertex stage then
   * declares `uMorphs`, `uMorphWeights`, `uMorphWidth` and `uMorphRow`,
   * which the scene binds from the geometry's packed targets and the
   * mesh's morph owner (a mesh whose geometry carries none is rejected
   * at add()); the fragment is unchanged. */
  morph?: boolean
  /** Place each copy by its instance matrix (INSTANCE_MATRIX under
   * uModel, normals through instanceNormalMatrix): the vertex stage of a
   * material for createInstancedMesh. The class then declares
   * INSTANCE_MATRIX_ATTRIBUTES; the fragment is unchanged. */
  instanced?: boolean
  /** Multiply the base by the per-instance `iColor` (implies `instanced`;
   * the class declares INSTANCE_COLOR_ATTRIBUTES too): vColor carries it,
   * times aColor under `vertexColors`. */
  instanceColors?: boolean
  /** GLSL spliced at file scope, before main: the uniforms, constants and
   * helper functions `surface` calls. */
  prelude?: string
  /** GLSL declaring `void surface(inout Surface s)`: the material's own
   * say over the fragment, called once the program has filled `s` from
   * its options (base from uColor, the map and the vertex color; the
   * normal, bent by the normal map; emissive, ambient, and the light
   * model's fields from the per-entry uniforms) and before it shades.
   * Rewrite any field, or `discard`. Runs in the SHADOW source too with
   * the same base and the geometric normal, so what it discards casts no
   * shadow. Reads the varyings and prelude's names. */
  surface?: string
}

/**
 * The option set `standardFragment` builds from: every lit option but
 * the Blinn-Phong ones (`specularMap`; `env`, since the environment is
 * always composed), plus the two packed data maps.
 */
export type StandardSourceOptions = Omit<LitSourceOptions, "specularMap" | "env"> & {
  /** `uniform sampler2D uMetalnessMap`: its BLUE channel scales
   * uMetalness per fragment (Three's metalnessMap, glTF's packed
   * channel). */
  metalnessMap?: boolean
  /** `uniform sampler2D uRoughnessMap`: its GREEN channel scales
   * uRoughness (Three's roughnessMap, glTF's packed channel - bind the
   * same texture to both). */
  roughnessMap?: boolean
}

// The resolved option set: every flag concrete, every slot a string, so
// the builders below never re-apply a default and a stock material's class key and
// its program cannot drift apart.
type LitSource = {
  map: boolean
  vertexColors: boolean
  triplanar: boolean
  transparent: boolean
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
  prelude: string
  surface: string
  // The light model: Blinn-Phong (`phong`) or GGX metalness/roughness
  // (`standard`, which also samples the environment unconditionally).
  brdf: "blinn" | "ggx"
  metalnessMap: boolean
  roughnessMap: boolean
}

function resolveLit(o: LitSourceOptions): LitSource {
  return {
    map: o.map === true,
    vertexColors: o.vertexColors === true,
    triplanar: o.triplanar === true && o.map === true,
    transparent: o.transparent === true,
    receiveShadow: o.receiveShadow !== false,
    cull: o.cull ?? "back",
    alphaTest: o.alphaTest === true,
    fog: o.fog ?? true,
    normalMap: o.normalMap === true,
    emissive: o.emissive === true || o.emissiveMap === true,
    emissiveMap: o.emissiveMap === true,
    specularMap: o.specularMap === true,
    env: o.env === true,
    lightMap: o.lightMap === true,
    mapTransform: o.mapTransform === true,
    skinned: o.skinned === true,
    instanced: o.instanced === true || o.instanceColors === true,
    instanceColors: o.instanceColors === true,
    morph: o.morph === true,
    prelude: o.prelude ?? "",
    surface: o.surface ?? "",
    brdf: "blinn",
    metalnessMap: false,
    roughnessMap: false,
  }
}

function resolveStandard(o: StandardSourceOptions): LitSource {
  return {
    ...resolveLit(o),
    specularMap: false,
    env: true,
    brdf: "ggx",
    metalnessMap: o.metalnessMap === true,
    roughnessMap: o.roughnessMap === true,
  }
}

/** Whether the source samples anything by uv - then litBase resolves the
 * `uv` local (transformed when mapTransform) both passes sample by. */
function litUv(c: LitSource): boolean {
  return (c.map && !c.triplanar) || c.normalMap || c.emissiveMap || c.specularMap || c.metalnessMap || c.roughnessMap
}

// The varyings both lit sources read. The shadow source declares the same
// set even where it uses none of them, so a surface function written
// against the main pass compiles unchanged there.
function litVaryings(c: LitSource): string {
  return glsl`
    in vec3 vWorldPos;
    in vec3 vNormal;
    in vec2 vUv;
    ${c.vertexColors || c.instanceColors ? "in vec4 vColor;" : ""}
    ${c.lightMap ? "in vec2 vUv2;" : ""}
  `
}

// Base color to cutout, shared by the main and shadow sources: uColor,
// the map (by UV or triplanar), the vertex color, then the alphaTest
// discard. `n` is the surface normal the sampling and the surface slot
// see: flipped toward the viewer in the main pass of a program that shows
// back faces, the plain geometric normal in the shadow pass (which draws
// the other side of the surface; triplanar weights are abs(n), so the
// sample is the same either way).
function litBase(c: LitSource, flip: boolean): string {
  return glsl`
    vec3 n = normalize(vNormal);
    ${flip ? "if (!gl_FrontFacing) n = -n;" : ""}
    ${litUv(c) ? `vec2 uv = ${c.mapTransform ? "vUv * uMapTransform.xy + uMapTransform.zw" : "vUv"};` : ""}
    vec4 base = uColor;
    ${
      c.map
        ? c.triplanar
          ? `vec3 w = pow(abs(n), vec3(4.0));
    w /= w.x + w.y + w.z;
    vec3 p = (vWorldPos + uOrigin) * uTriplanar;
    base *= texture(uMap, p.yz) * w.x + texture(uMap, p.xz) * w.y + texture(uMap, p.xy) * w.z;`
          : "base *= texture(uMap, uv);"
        : ""
    }
    ${c.vertexColors || c.instanceColors ? "base *= vColor;" : ""}
    ${c.alphaTest ? "if (base.a < uAlphaTest) discard;" : ""}
  `
}

/**
 * The vertex stage the stock lit materials pair with a given option set: LIT_VERTEX, or
 * LIT_VERTEX_COLORED when the fragment reads vColor. The shadow source
 * takes this same stage, which is what lets a surface function read the
 * same varyings in both passes.
 */
export function litVertex(o: LitSourceOptions = {}): string {
  let c = resolveLit(o)
  return litVertexSource(c.vertexColors, c.lightMap, c.skinned, c.instanced, c.instanceColors, c.morph)
}

/**
 * The `phong` fragment source for an option set - the exact program `phong`
 * itself builds, composed from the constants above. Pair it with
 * litVertex(o) in a shaderMaterialClass to get a Blinn-Phong material with your
 * own GLSL in it, and pass litShadowFragment(o) alongside when it can
 * discard.
 *
 * Per-entry uniforms to supply on instance(): `uColor` (premultiplied
 * vec4), `uSpecular`, `uShininess`, plus `uMap`/`uTriplanar`/`uAlphaTest`/
 * `uNormalMap`+`uNormalScale`/`uEmissive`/`uEmissiveMap`/`uSpecularMap`/
 * `uLightMap`+`uLightMapIntensity`/`uMapTransform`
 * for the options that declare them, plus whatever `prelude` declares.
 * Everything else - the lights, the hemisphere, the camera position, the
 * shadow set, the fog - is written by the scene.
 */
export function phongFragment(o: LitSourceOptions = {}): string {
  return lightingFragment(resolveLit(o))
}

/**
 * The `standard` fragment source for an option set - the exact program
 * `standard` builds: the lit program (base, cutout, normal map, the
 * light and shadow loop, emissive, fog, output) shaded with the GGX
 * metalness/roughness model (PBR) instead of Blinn-Phong, and the
 * scene's ENVIRONMENT sampled unconditionally as the split sum
 * (envRadiance times envBrdf). Pair it with litVertex(o), and with
 * litShadowFragment(o) when it can discard, exactly as phongFragment.
 *
 * Per-entry uniforms: `uColor` (premultiplied vec4), `uMetalness`,
 * `uRoughness`, `uMetalnessMap` (blue channel) and `uRoughnessMap`
 * (green) when declared, plus the lit slots the options declare
 * (`uMap`/`uTriplanar`/`uAlphaTest`/`uNormalMap`+`uNormalScale`/
 * `uEmissive`/`uEmissiveMap`/`uLightMap`+`uLightMapIntensity`/
 * `uMapTransform`) and whatever `prelude` declares.
 */
export function standardFragment(o: StandardSourceOptions = {}): string {
  return lightingFragment(resolveStandard(o))
}

// The one lit program, both light models: the options fill a Surface,
// the scene set shades it. What the brdf changes: the material uniforms
// and the shade function (shadeBlinn mixes a fresnel-weighted mirror in
// when asked; shadePbr adds the split-sum term always). The light
// convention is Godot's and Unity's for both: a light of intensity 1
// lights a white diffuse surface to 1 face-on, and the GGX lobe carries
// the pi its normalisation assumes (PBR's doc).
function lightingFragment(c: LitSource): string {
  let alpha = c.transparent ? "s.base.a" : "1.0"
  let ggx = c.brdf === "ggx"
  let specularMap = c.specularMap ? " * texture(uSpecularMap, uv).r" : ""
  return glsl`
    ${litVaryings(c)}
    uniform vec4 uColor;
    ${c.map ? "uniform sampler2D uMap;" : ""}
    ${ggx ? "uniform float uMetalness;\n    uniform float uRoughness;" : "uniform float uSpecular;\n    uniform float uShininess;"}
    ${c.metalnessMap ? "uniform sampler2D uMetalnessMap;" : ""}
    ${c.roughnessMap ? "uniform sampler2D uRoughnessMap;" : ""}
    ${c.triplanar ? "uniform float uTriplanar;" : ""}
    ${c.alphaTest ? "uniform float uAlphaTest;" : ""}
    ${c.emissive ? "uniform vec3 uEmissive;" : ""}
    ${c.emissiveMap ? "uniform sampler2D uEmissiveMap;" : ""}
    ${c.specularMap ? "uniform sampler2D uSpecularMap;" : ""}
    ${c.env && !ggx ? "uniform float uReflectivity;" : ""}
    ${c.lightMap ? "uniform sampler2D uLightMap;\n    uniform float uLightMapIntensity;" : ""}
    ${c.mapTransform ? "uniform vec4 uMapTransform;" : ""}
    ${c.normalMap ? NORMAL_MAP : ""}
    ${sceneSource({ receiveShadow: c.receiveShadow, env: c.env, fog: c.fog })}
    ${LOD_FADE}
    ${c.prelude}
    ${c.surface}

    void main() {
      lodFade();
      ${litBase(c, c.cull !== "back")}
      ${c.normalMap ? "n = perturbNormal(n, vWorldPos, uv);" : ""}
      Surface s = surfaceOf(base, n);
      ${
        ggx
          ? `s.metalness = uMetalness${c.metalnessMap ? " * texture(uMetalnessMap, uv).b" : ""};
      s.roughness = uRoughness${c.roughnessMap ? " * texture(uRoughnessMap, uv).g" : ""};`
          : `s.specular = uSpecular${specularMap};
      s.shininess = uShininess;
      ${c.env ? `s.reflectivity = uReflectivity${specularMap};` : ""}`
      }
      ${c.emissive ? `s.emissive = uEmissive${c.emissiveMap ? " * texture(uEmissiveMap, uv).rgb" : ""};` : ""}
      ${c.lightMap ? "s.ambient = texture(uLightMap, vUv2).rgb * uLightMapIntensity;" : ""}
      ${c.surface ? "surface(s);" : ""}
      vec3 rgb = ${ggx ? "shadePbr" : "shadeBlinn"}(s, vWorldPos);
      fragColor = sceneOutput(rgb, ${alpha}, vWorldPos);
    }
  `
}

/**
 * The depth-pass source that makes a discarding lit material cast what it
 * actually draws: the same base, cutout and surface function as
 * phongFragment(o), and nothing after them (no lighting, no fog - a shadow
 * has neither). Undefined when the option set cannot discard (no
 * alphaTest, no surface), which means the scene's default depth material
 * is already right and the material should carry no `shadow` of its own.
 *
 * Use it as a second shaderMaterialClass on litVertex(o) with the
 * OPPOSITE cull (Three's shadowSide rule: `cull: "back"` casts from
 * "front"), instanced with the uniforms this source declares - uColor,
 * plus uMap/uTriplanar/uAlphaTest/prelude's as opted into - and passed as
 * the main instance's `shadow`.
 */
export function litShadowFragment(o: LitSourceOptions = {}): string | undefined {
  let c = resolveLit(o)
  if (!c.alphaTest && !c.surface) return undefined
  return glsl`
    ${litVaryings(c)}
    uniform vec4 uColor;
    ${c.map ? "uniform sampler2D uMap;" : ""}
    ${c.triplanar ? "uniform float uTriplanar;\n    uniform vec3 uOrigin;" : ""}
    ${c.alphaTest ? "uniform float uAlphaTest;" : ""}
    ${c.mapTransform ? "uniform vec4 uMapTransform;" : ""}
    ${SURFACE}
    ${c.prelude}
    ${c.surface}

    void main() {
      ${litBase(c, false)}
      ${c.surface ? "Surface s = surfaceOf(base, n);\n      surface(s);" : ""}
      fragColor = vec4(1.0);
    }
  `
}

/**
 * The unlit vertex stage: model then view-projection, with UV and world
 * position as varyings (vWorldPos is the fog distance input; a fragment
 * that reads neither leaves the outs unmatched, which links fine).
 * aNormal from the shared layout is deliberately not declared - inactive
 * attributes are skipped and only the stride accounts for them.
 */
export const UNLIT_VERTEX = glsl`
  in vec3 aPos;
  in vec2 aUV;
  out vec2 vUv;
  out vec3 vWorldPos;
  uniform mat4 uModel;
  uniform mat4 uViewProj;

  void main() {
    vec4 world = uModel * vec4(aPos, 1.0);
    vWorldPos = world.xyz;
    gl_Position = uViewProj * world;
    vUv = aUV;
  }
`

/**
 * The option set the unlit builders take: LitSourceOptions minus
 * everything lighting decides (no triplanar, receiveShadow)
 * and minus cull (the unlit fragment has no facing-dependent code - cull
 * is pure pipeline state, passed to shaderMaterialClass directly). The
 * slots follow the lit contract; the varyings here are vUv and vWorldPos
 * only.
 */
export type UnlitSourceOptions = {
  /** The fragment samples a `uniform sampler2D uMap`, tinted by uColor. */
  map?: boolean
  /** Multiply the base by the "colored" layout's per-vertex aColor (see
   * the lit option): unlitVertex(o) forwards it as vColor, times iColor
   * under instanceColors. */
  vertexColors?: boolean
  /** Write the base alpha through and blend; opaque (the default) writes
   * alpha 1. */
  transparent?: boolean
  /** Declare `uniform float uAlphaTest` and discard below it. */
  alphaTest?: boolean
  /** Compose the scene's fog over the result (default true); "additive"
   * for a `blend: "add"` program, which fades toward black instead of the
   * fog color (see FOG). */
  fog?: boolean | "additive"
  /** Declare `uniform vec4 uMapTransform` ([repeatU, repeatV, offsetU,
   * offsetV]) and sample the map at `vUv * repeat + offset` (see the lit
   * option of the same name). Needs `map`. */
  mapTransform?: boolean
  /** Skin positions by the "skinned" layout against uBones (see the lit
   * option); unlitVertex(o) reads it, the fragment is unchanged. */
  skinned?: boolean
  /** Displace positions by the geometry's morph targets (see the lit
   * option); unlitVertex(o) reads it, the fragment is unchanged. */
  morph?: boolean
  /** Place each copy by its instance matrix (see the lit option);
   * unlitVertex(o) reads it, the fragment is unchanged. */
  instanced?: boolean
  /** Multiply the base by the per-instance `iColor` (implies `instanced`;
   * see the lit option): the one per-copy value an unlit fleet wants. */
  instanceColors?: boolean
  /** The sprite material's radial shape: declare `uniform float
   * uFalloff` and multiply the base (color and alpha, the premultiplied
   * rule) by `(1 - 2 * |vUv - 0.5|)^uFalloff` clamped over the quad's
   * inscribed disc, after the cutout and before the surface slot. Reads
   * vUv, so the fragment declares it with or without a map. */
  radial?: boolean
  /** GLSL spliced at file scope, before main. */
  prelude?: string
  /** GLSL declaring `void surface(inout Surface s)`, called with the base
   * resolved (see the lit slot): the unlit program shades nothing, so only
   * `s.base` is read back and `s.normal` is zero (no normal varying). A
   * `discard` inside it runs in the shadow source too. */
  surface?: string
}

type UnlitSource = {
  map: boolean
  vertexColors: boolean
  transparent: boolean
  alphaTest: boolean
  fog: boolean | "additive"
  mapTransform: boolean
  skinned: boolean
  instanced: boolean
  instanceColors: boolean
  morph: boolean
  radial: boolean
  prelude: string
  surface: string
}

function resolveUnlit(o: UnlitSourceOptions): UnlitSource {
  return {
    map: o.map === true,
    vertexColors: o.vertexColors === true,
    transparent: o.transparent === true,
    alphaTest: o.alphaTest === true,
    fog: o.fog ?? true,
    mapTransform: o.mapTransform === true && o.map === true,
    skinned: o.skinned === true,
    instanced: o.instanced === true || o.instanceColors === true,
    instanceColors: o.instanceColors === true,
    morph: o.morph === true,
    radial: o.radial === true,
    prelude: o.prelude ?? "",
    surface: o.surface ?? "",
  }
}

/**
 * The vertex stage `unlit` pairs with an option set: UNLIT_VERTEX, or its
 * colored form (aColor forwarded as vColor) when `vertexColors`, its
 * skinned form (the skin matrix applied before uModel) when `skinned`,
 * its instanced form (the instance matrix under uModel, iColor forwarded
 * as vColor under `instanceColors`) when `instanced`. vColor carries the
 * vertex color, the instance color, or their product, as in lit.
 */
export function unlitVertex(o: UnlitSourceOptions = {}): string {
  let c = resolveUnlit(o)
  if (!c.vertexColors && !c.skinned && !c.instanced && !c.morph) return UNLIT_VERTEX
  let color = c.vertexColors && c.instanceColors ? "aColor * iColor" : c.vertexColors ? "aColor" : c.instanceColors ? "iColor" : ""
  return glsl`
  in vec3 aPos;
  in vec2 aUV;
  ${c.vertexColors ? "in vec4 aColor;" : ""}
  ${c.morph ? MORPH_DECLS : ""}
  ${c.skinned ? SKIN_DECLS : ""}
  ${c.instanced ? INSTANCE_MATRIX : ""}
  ${c.instanceColors ? "in vec4 iColor;" : ""}
  out vec2 vUv;
  out vec3 vWorldPos;
  ${color ? "out vec4 vColor;" : ""}
  uniform mat4 uModel;
  uniform mat4 uViewProj;

  void main() {
    ${c.morph ? MORPH_APPLY_POSITION : ""}
    ${c.skinned ? SKIN_MATRIX : ""}
    vec4 world = ${instancedPosition(c.skinned, c.instanced, c.morph)};
    vWorldPos = world.xyz;
    gl_Position = uViewProj * world;
    vUv = aUV;
    ${color ? `vColor = ${color};` : ""}
  }
`
}

/** The unlit base sample: uColor times the (possibly transformed) map,
 * times the vertex and instance colors when the material carries them. */
function unlitBase(c: UnlitSource): string {
  let uv = c.mapTransform ? "vUv * uMapTransform.xy + uMapTransform.zw" : "vUv"
  let base = c.map ? `vec4 base = texture(uMap, ${uv}) * uColor;` : "vec4 base = uColor;"
  return c.vertexColors || c.instanceColors ? base + "\n      base *= vColor;" : base
}

/**
 * The `unlit` fragment source for an option set (sprite shares it): the
 * color, times the map when there is one, the cutout, the surface slot,
 * then the scene tail (sceneOutput: fog unless opted out, exposure, tone
 * mapping, encode) like every library fragment. An opaque program writes
 * alpha 1: the scene target is composited premultiplied, so a leaked
 * texel alpha would punch a hole through an opaque draw. Pair with
 * UNLIT_VERTEX (or a custom vertex stage writing vUv/vWorldPos, as sprite
 * does - vWorldPos is read whether or not the program fogs).
 *
 * Per-entry uniforms on instance(): `uColor` (linear light, premultiplied
 * vec4), plus `uMap`/`uAlphaTest`/`uFalloff` for the options that declare
 * them, plus whatever `prelude` declares.
 */
export function unlitFragment(o: UnlitSourceOptions = {}): string {
  let c = resolveUnlit(o)
  let alpha = c.transparent ? "base.a" : "1.0"
  return glsl`
    ${c.map || c.radial ? "in vec2 vUv;" : ""}
    in vec3 vWorldPos;
    ${c.vertexColors || c.instanceColors ? "in vec4 vColor;" : ""}
    ${c.map ? "uniform sampler2D uMap;" : ""}
    uniform vec4 uColor;
    ${c.alphaTest ? "uniform float uAlphaTest;" : ""}
    ${c.mapTransform ? "uniform vec4 uMapTransform;" : ""}
    ${c.radial ? "uniform float uFalloff;" : ""}
    ${sceneSource({ lights: false, fog: c.fog })}
    ${LOD_FADE}
    ${c.prelude}
    ${c.surface}
    void main() {
      lodFade();
      ${unlitBase(c)}
      ${c.alphaTest ? "if (base.a < uAlphaTest) discard;" : ""}
      ${c.radial ? "base *= pow(clamp(1.0 - 2.0 * length(vUv - 0.5), 0.0, 1.0), uFalloff);" : ""}
      ${c.surface ? "Surface s = surfaceOf(base, vec3(0.0));\n      surface(s);\n      base = s.base;" : ""}
      fragColor = sceneOutput(base.rgb, ${alpha}, vWorldPos);
    }
  `
}

/**
 * The depth-pass source for a discarding unlit material, litShadowFragment's
 * unlit twin: the same base and discards, nothing else. Undefined when
 * the option set cannot discard. Pair with UNLIT_VERTEX and the opposite
 * cull, instanced with the uniforms it declares.
 */
export function unlitShadowFragment(o: UnlitSourceOptions = {}): string | undefined {
  let c = resolveUnlit(o)
  if (!c.alphaTest && !c.surface) return undefined
  return glsl`
    ${c.map ? "in vec2 vUv;" : ""}
    ${c.vertexColors || c.instanceColors ? "in vec4 vColor;" : ""}
    uniform vec4 uColor;
    ${c.map ? "uniform sampler2D uMap;" : ""}
    ${c.alphaTest ? "uniform float uAlphaTest;" : ""}
    ${c.mapTransform ? "uniform vec4 uMapTransform;" : ""}
    ${SURFACE}
    ${c.prelude}
    ${c.surface}
    void main() {
      ${unlitBase(c)}
      ${c.alphaTest ? "if (base.a < uAlphaTest) discard;" : ""}
      ${c.surface ? "Surface s = surfaceOf(base, vec3(0.0));\n      surface(s);" : ""}
      fragColor = vec4(1.0);
    }
  `
}
