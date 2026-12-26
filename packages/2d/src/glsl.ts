// The sprite GLSL and the instance layouts: what a layer's material
// compiles over, and what an app composes its own stages from
// (`@solidrt/2d/glsl`, the twin of `@solidrt/3d/glsl`).
//
// The VERTEX side is one stage for every layer kind: a unit quad (on a
// HULL layer the frame's mesh, see spriteCornerSource) instanced over the
// layer's records, mapped world -> clip through
// uCamera (offset + zoom), uCameraRot ([cos, sin, pivotX, pivotY]: the
// camera rotation about the pivot, identity [1, 0, 0, 0]) and uViewport -
// the projectCamera mapping (camera.ts) spelled in GLSL; the two must
// agree. World and clip space are both y-down (core gpu.ts pixel
// contract), so the mapping carries NO flip anywhere - do not add one.
// The stage reads its attributes BY NAME from whichever instance buffers
// the layer binds, which is why the two record layouts below share
// names: the records layer and the tile layer bind the 21-float
// RECORD_ATTRIBUTES, the node layer binds the core-written
// POSE_ATTRIBUTES (slot 0, the Pose2D record [x, y, angle, sx, sy, skew,
// side])
// and the JS-written SPRITE_ATTRIBUTES (slot 1); a material's own instance
// buffers follow. iRenderOrder is read by no stage - it exists for the
// core's instanceOrder (orderBy: "renderOrder"); a declared attribute
// without an active program attribute is skipped, its bytes pad the
// stride. The axes a stage places along come from the pose source the
// layer prepends (spritePoseSource): on a node layer they carry the
// record's skew, the shear a per-axis group scale gives a turned sprite.
//
// The FRAGMENT side is GENERATED per layer (spriteSource): one sampler
// per declared atlas, the record's flat atlas index picking it - the
// multi-texture batch of PixiJS and Phaser, where Unity and Godot break
// the batch on every texture change - with a distance-field decode in
// the branch of every atlas declared `sdf` (Atlas.sdf). The set fills a
// `Sprite` struct, the contract every look is written against: the
// stock fragment (unlitFragment) is a surface slot over it, a custom
// fragment (shaderMaterialClass) a main of its own over the same set.
// The layer prepends the set to whatever fragment the material carries,
// so a fragment never names a sampler or branches on an atlas itself.
//
// `outline` is a width in WORLD pixels and an rgba; the vertex stage turns
// the width into screen pixels through the camera zoom and the
// screen-size clamp, so an outline scales with its glyph. A colour atlas
// ignores it. The vertex stage applies the screen-size clamp
// (SpriteOptions.minScreenPx/maxScreenPx) through core's screenSizeScale:
// the quad scales uniformly so its clamp side (spriteClampSide: the
// sprite's own smaller side times the most its groups stretch it) stays
// within the bounds at the camera's zoom (the pixels per world unit), and
// picking applies the JS twin, over the core's same side
// (spatial.clampSide), to the box it tests. The rotations here (clockwise,
// y-down) and their JS partners must agree: iRot with pointInSprite in
// pick.ts, uCameraRot with projectCamera in camera.ts. The differential
// checks guard the JS side against oracles but NOT against these
// shaders - if you touch one rotation, touch all.
import { glsl, SCREEN_SIZE_GLSL, SKIN_DECLS, SKIN_MATRIX, VERTEX_FORMATS } from "@solidrt/core/gpu"
import type { TextureBindings, TextureId, VertexAttribute, VertexFormat } from "@solidrt/core/gpu"
import { MESH_COUNT_BYTE, MESH_FLOATS, MESH_LATTICE } from "./sprite-mesh.ts"
import { MAX_SKELETON_PAGES, SKELETON_ADDITIVE_FLAG, SKELETON_VERTEX_LAYOUT } from "./skeleton-file.ts"

/** What a layer's generated GLSL reads of a declared atlas: whether it is
 * a distance field and its range (see `Atlas.sdf`), for the fragment set,
 * and whether it samples a mip chain (`Atlas.mipmap`), for a hull layer's
 * push. An Atlas record is one. */
export type AtlasShading = { sdf?: { range: number }; mipmap?: boolean }

/** The core-written pose record of the node layer (slot 0): the Pose2D
 * projection [x, y, angle, sx, sy, skew, side] (`flux:spatial`'s
 * bindPoseRecord): the world position, the turn of the x axis, the two
 * axis lengths (sy negative under a mirror), the turn of the y axis away
 * from a right angle (0 without shear) and the clamp side (what a screen
 * floor or ceiling measures the sprite by). The last two are one
 * attribute, `iSkewSide`, which the pose source reads (spriteAxes,
 * spriteClampSide); a stage never declares it itself. */
export const POSE_ATTRIBUTES: VertexAttribute[] = [
  { name: "iPos", format: "float32x2" },
  { name: "iRot", format: "float32" },
  { name: "iScale", format: "float32x2" },
  { name: "iSkewSide", format: "float32x2" },
]

/** The JS-written sprite record of the node layer (slot 1, 21 floats):
 * [u0, v0, u1, v1, tintR, tintG, tintB, tintA, renderOrder, minScreenPx,
 * maxScreenPx, atlas, outlineWidth, outlineR, outlineG, outlineB, outlineA,
 * box left, top, right, bottom]. `iAtlas` takes the atlas index and, beside
 * it, the outline's width: an attribute of its own would leave a material
 * one slot less. The box (`iBox`) is the drawn quad's edges
 * in box units about the pose position, the anchor, the frame's trim and
 * the flips composed (spritePlace), stored as offsets from the centered
 * quad [-0.5, -0.5, 0.5, 0.5], so zeros are a centered, untrimmed sprite. */
export const SPRITE_ATTRIBUTES: VertexAttribute[] = [
  { name: "iUv", format: "float32x4" },
  { name: "iTint", format: "float32x4" },
  { name: "iRenderOrder", format: "float32" },
  { name: "iScreenPx", format: "float32x2" },
  { name: "iAtlas", format: "float32x2" },
  { name: "iOutline", format: "float32x4" },
  { name: "iBox", format: "float32x4" },
]

/** The records layer's and the tile layer's one record (21 floats):
 * [cx, cy, w, h, u0, v0, u1, v1, rot, tintR, tintG, tintB, tintA,
 * minScreenPx, maxScreenPx, atlas, outlineWidth, outlineR, outlineG,
 * outlineB, outlineA]. */
export const RECORD_ATTRIBUTES: VertexAttribute[] = [
  { name: "iPos", format: "float32x2" },
  { name: "iScale", format: "float32x2" },
  { name: "iUv", format: "float32x4" },
  { name: "iRot", format: "float32" },
  { name: "iTint", format: "float32x4" },
  { name: "iScreenPx", format: "float32x2" },
  { name: "iAtlas", format: "float32x2" },
  { name: "iOutline", format: "float32x4" },
]

/** The mesh field a HULL layer appends to its record (MESH_FLOATS
 * floats, the packed ring of sprite-mesh.ts): read by spriteCorner, never
 * by a stage itself. */
export const MESH_ATTRIBUTES: VertexAttribute[] = [
  { name: "iMesh0", format: "float32x4" },
  { name: "iMesh1", format: "float32x2" },
]

/** The attribute names the layers' own records and the per-vertex corner
 * buffers take: what a material's instance buffers may not reuse. */
export const LAYER_ATTRIBUTE_NAMES: readonly string[] = ["aPos", "aCorner", ...[...POSE_ATTRIBUTES, ...SPRITE_ATTRIBUTES, ...RECORD_ATTRIBUTES, ...MESH_ATTRIBUTES].map(a => a.name)]

/** How far, in screen pixels, a hull layer's vertex stage pushes each mesh
 * point out beyond the shape: about a pixel, what the distance-field
 * decode's half-pixel edge reaches past the covered texels (the mesh's
 * half-texel padding already holds a level-0 bilinear tap). */
export const MESH_EDGE_PX = 1
/** The push over a layer with a mipmapped atlas: a minified tap reads a
 * coarser level, whose texels average up to twice the screen footprint
 * and whose bilinear reach is one and a half of them, so blurred colour
 * lands up to about three screen pixels past the shape. */
export const MESH_MIP_EDGE_PX = 3
// The floor of a miter's denominator (1 + cos of the turn): only a
// zero-angle tip reaches it, which the pure mesh never makes.
const MITER_EPSILON = 1e-6
// The floor of the squared skew grip (spriteSkewGrip): a skew near a
// right angle collapses the sprite to a line, and the grip's floor keeps
// the hull push finite there (at most 100 times the unsheared push, a
// shear far past what any group scale draws legibly).
const SKEW_GRIP_FLOOR = 1e-4

/**
 * The pose source a layer PREPENDS to its material's vertex stage, before
 * the corner source: `void spriteAxes(float rot, out vec2 axisX, out vec2
 * axisY)`, the world directions a sprite's local x and y run along,
 * `float spriteSkewGrip()`, the least factor a shear shortens a distance
 * by (1 without shear), and `float spriteClampSide(vec2 size)`, the side
 * the screen-size clamp measures: what a stage hands core's
 * `screenSizeScale(side, zoom, iScreenPx)`, with the record's `iScale` as
 * `size`. SPRITE_VERTEX_BODY places the corner along the axes, `center +
 * corner.x * axisX + corner.y * axisY`; a stage that places by hand calls
 * spriteAxes too, or it draws a sheared sprite as a rectangle. A stage
 * that clamps measures by spriteClampSide: it is the side the pick and
 * the culling use too.
 *
 * `skewed` is a node layer's: its pose record carries the skew and the
 * side (iSkewSide, POSE_ATTRIBUTES), so axisY is turned by `rot + skew`,
 * which draws the parallelogram a per-axis group scale makes of a turned
 * sprite, the shape picking and the queries use, and the clamp side is
 * the one the core staged: the sprite's own smaller side times the most
 * its groups stretch it, so a group's squash or flip never grows a
 * floored sprite (0 for a sprite without a floor or a ceiling, which the
 * clamp leaves unscaled before it divides). Record and tile layers have no skew and no groups: the
 * axes are one cos/sin pair at a right angle, the grip is 1 and the side
 * is the smaller of `size`. The
 * basis is written by components, never through a matrix constructor
 * (okf/notes/gpu-driver-faults.md, angle scalarizeVecAndMatConstructorArgs,
 * and the open check "No shader translator on the native drivers").
 */
export function spritePoseSource(skewed: boolean): string {
  if (!skewed) {
    return glsl`
  void spriteAxes(float rot, out vec2 axisX, out vec2 axisY) {
    float c = cos(rot);
    float s = sin(rot);
    axisX = vec2(c, s);
    axisY = vec2(-s, c);
  }
  float spriteSkewGrip() {
    return 1.0;
  }
  float spriteClampSide(vec2 size) {
    return min(abs(size.x), abs(size.y));
  }
`
  }
  return glsl`
  in vec2 iSkewSide;
  void spriteAxes(float rot, out vec2 axisX, out vec2 axisY) {
    float k = rot + iSkewSide.x;
    axisX = vec2(cos(rot), sin(rot));
    axisY = vec2(-sin(k), cos(k));
  }
  // The smaller singular value of the unit basis [axisX, axisY], whose
  // axes meet at a right angle less the skew: sqrt(1 - |sin skew|).
  float spriteSkewGrip() {
    return sqrt(max(1.0 - abs(sin(iSkewSide.x)), ${SKEW_GRIP_FLOOR.toExponential()}));
  }
  // The side the core staged (spatial clamp_side); size goes unused.
  float spriteClampSide(vec2 size) {
    return iSkewSide.y;
  }
`
}

/**
 * The corner source a layer PREPENDS to its material's vertex stage (as
 * it prepends spriteSource to the fragment): the per-vertex corner input,
 * `bool spriteDrawsNothing(vec2 size)`, `vec2 spriteQuadSize(vec2 size)`,
 * `vec2 spriteCorner(vec2 size, float zoom, float outlinePx, vec4 uv)`,
 * `vec2 spritePlace(vec2 unit)`, and the position `SPRITE_NOWHERE`.
 *
 * `spriteDrawsNothing` is true for a sprite of zero drawn size on either
 * axis, the normal way to keep a slot free (a reserved capacity, a
 * particle pool at rest). A stage calls it first, before spriteCorner
 * and the camera mapping, and for such a sprite writes `gl_Position =
 * SPRITE_NOWHERE` and returns: every vertex lands on the same point past
 * the far plane, the primitive draws no fragment, and the vertex does
 * none of the work. It needs only the size, so none of the uniforms a
 * stage declares after this source; the size after the screen-size clamp
 * is safe to test, as screenSizeScale is 1 for a collapsed sprite.
 *
 * `spriteCorner` is the vertex's position in unit-quad space (-0.5..0.5
 * over the frame, u right, v down) - what a stage maps its uv through and
 * then places with spritePlace. `size` is the drawn quad's world size,
 * `spriteQuadSize` of the sprite's size (iScale times the screen-size
 * clamp), `zoom` the camera zoom (uCamera.z), `outlinePx` the outline in
 * screen pixels (zero without one), `uv` the record's iUv.
 *
 * `spritePlace` takes that unit-quad point to the sprite's box units about
 * its pose position: the quad the anchor, the frame's trim and the flips
 * put there (the node layer's `iBox` record field, decoded here). The
 * stage's world corner is `spritePlace(unit) * size`, with `size` the
 * sprite's (already clamped, so the clamp scales about the anchor).
 * `spriteQuadSize` is the size of that quad: the sprite's size times the
 * crop a trim keeps. On a record layer and a tile layer (no anchor, no
 * trim) both return their argument. EVERY vertex stage calls spritePlace
 * (shaderMaterialClass throws on one that does not): a stage that skips
 * it draws an anchored or trimmed sprite centered and whole.
 *
 * On a quad layer it is the unit quad's corner (`aPos`) and the arguments
 * go unused. On a HULL layer (an atlas with a mesh, see Atlas.mesh) it is
 * the mesh ring's point `aCorner` (the strip order, MESH_STRIP) of the
 * record's mesh field, pushed out along its miter by MESH_EDGE_PX (or
 * MESH_MIP_EDGE_PX over a mipmapped atlas) plus the outline, in screen
 * pixels (over spriteSkewGrip, from the pose source prepended before
 * this one, so the push still clears the edge of a sheared sprite),
 * plus half a lattice cell diagonal (what keeps
 * the packed, rounded points conservative), then mirrored on each axis
 * where the record's UV rect is reversed (a flip is stored as swapped
 * UVs, and the mesh is flip-independent). The miter's neighbours come
 * from the same record, so the push costs no fetch: a vertex reads the
 * ring's point count (MESH_COUNT_BYTE), its own point (a strip slot past
 * the ring is its last point, as the packed padding is) and the two ring
 * points beside it, three points and not the whole ring. The words are
 * picked by plain selects, never a local array indexed at run time,
 * which a driver may spill to scratch memory. A record whose mesh field
 * is zero draws the full quad, as a quad layer does, and so does a
 * zero-size one, for a stage that skips spriteDrawsNothing. The push may
 * leave the frame quad; the hull fragment set discards outside the frame
 * rect, so a hull layer never draws a pixel the quad would not.
 */
export function spriteCornerSource(atlases: readonly AtlasShading[], hull: boolean, placed: boolean): string {
  let place = placed
    ? glsl`
  in vec4 iBox;
  // The crop's size: the box's extent is one unit plus the offsets.
  vec2 spriteQuadSize(vec2 size) {
    return size * (1.0 + iBox.zw - iBox.xy);
  }
  // The unit quad's -0.5..0.5 onto the box's edges.
  vec2 spritePlace(vec2 unit) {
    return mix(iBox.xy - 0.5, iBox.zw + 0.5, unit + 0.5);
  }
`
    : glsl`
  vec2 spriteQuadSize(vec2 size) {
    return size;
  }
  vec2 spritePlace(vec2 unit) {
    return unit;
  }
`
  let drawsNothing = glsl`
  // Where a sprite that draws nothing puts every vertex: past the far
  // plane (z > w), so its collapsed primitive is clipped whole.
  const vec4 SPRITE_NOWHERE = vec4(0.0, 0.0, 2.0, 1.0);
  bool spriteDrawsNothing(vec2 size) {
    return size.x == 0.0 || size.y == 0.0;
  }
  ${place}
`
  if (!hull) {
    return glsl`
  in vec2 aPos;
  ${drawsNothing}
  vec2 spriteCorner(vec2 size, float zoom, float outlinePx, vec4 uv) {
    return aPos;
  }
`
  }
  let edgePx = atlases.some(a => a.mipmap === true) ? MESH_MIP_EDGE_PX : MESH_EDGE_PX
  let words = ""
  for (let i = 0; i < MESH_FLOATS - 1; i++) words += `w == ${i} ? ${i < 4 ? "iMesh0" : "iMesh1"}.${"xyzw"[i % 4]} : `
  words += `iMesh1.${"xyzw"[(MESH_FLOATS - 1) % 4]}`
  return glsl`
  in float aCorner;
  in vec4 iMesh0;
  in vec2 iMesh1;
  ${drawsNothing}
  // Byte b of the mesh field: 3 bytes to an integer-valued float.
  uint spriteMeshByte(int b) {
    int w = b / 3;
    float word = ${words};
    return (uint(word) >> uint(8 * (b % 3))) & 255u;
  }
  // Ring point i of the mesh field, in unit-quad space over extent.
  vec2 spriteMeshPoint(int i, vec2 extent) {
    vec2 p = vec2(float(spriteMeshByte(2 * i)), float(spriteMeshByte(2 * i + 1))) / ${MESH_LATTICE.toFixed(1)};
    return (p - 0.5) * extent;
  }
  vec2 spriteCorner(vec2 size, float zoom, float outlinePx, vec4 uv) {
    int k = int(aCorner);
    int count = int(spriteMeshByte(${MESH_COUNT_BYTE}));
    if (spriteDrawsNothing(size) || count == 0) {
      // No mesh: the full quad, its last corner repeated over the strip's
      // padding (and a zero-size sprite collapses either way).
      vec2 quad = k == 0 ? vec2(0.0) : k == 1 ? vec2(1.0, 0.0) : k == 2 ? vec2(1.0) : vec2(0.0, 1.0);
      return quad - 0.5;
    }
    vec2 extent = abs(size);
    int i = min(k, count - 1);
    vec2 p = spriteMeshPoint(i, extent);
    vec2 a = spriteMeshPoint((i + count - 1) % count, extent);
    vec2 b = spriteMeshPoint((i + 1) % count, extent);
    // The ring turns with a positive cross product, so (e.y, -e.x) is
    // each edge's outward normal; the miter offsets both edges by push.
    // The screen part is divided by the skew grip as well: a shear
    // shortens a local distance by up to that factor on the way to the
    // world, and the push must still clear the edge there.
    float push = (${edgePx.toFixed(1)} + abs(outlinePx)) / (zoom * spriteSkewGrip()) + 0.5 * length(extent) / ${MESH_LATTICE.toFixed(1)};
    vec2 e1 = normalize(p - a);
    vec2 e2 = normalize(b - p);
    vec2 n1 = vec2(e1.y, -e1.x);
    vec2 n2 = vec2(e2.y, -e2.x);
    p += push * (n1 + n2) / max(1.0 + dot(n1, n2), ${MITER_EPSILON.toExponential()});
    vec2 unit = p / extent;
    if (uv.z < uv.x) unit.x = -unit.x;
    if (uv.w < uv.y) unit.y = -unit.y;
    return unit;
  }
`
}

/** The uniforms every 2d vertex stage must declare and use: the camera
 * mapping is theirs (see SPRITE_VERTEX_BODY), and a stage without them
 * cannot place a sprite. shaderMaterialClass checks for them. */
export const VERTEX_UNIFORMS: readonly string[] = ["uCamera", "uCameraRot", "uViewport"]

/**
 * The varyings the fragment set reads and the uniforms the mapping
 * needs: what a custom vertex stage declares beside its own `in`s.
 * vUv is the sample uv, vFrame the frame's UV rect (flat), vTint the
 * sprite's tint, vAtlas the sampler index (flat), vOutlineColor and
 * vOutlinePx the outline a distance-field atlas draws (flat; their signs
 * tell the records of an outlined glyph apart, so pass them on as they
 * come. A stage that writes zeros draws no outline, and an outlined glyph's
 * letter twice).
 */
export const SPRITE_VARYINGS = glsl`
  out vec2 vUv;
  flat out vec4 vFrame;
  out vec4 vTint;
  flat out int vAtlas;
  flat out vec4 vOutlineColor;
  flat out float vOutlinePx;
  uniform vec2 uViewport;
  uniform vec4 uCamera;
  uniform vec4 uCameraRot;
`

/**
 * The world -> clip mapping and the varying writes, the tail of every
 * vertex stage: expects `unit` (the vertex in unit-quad space, what
 * spriteCorner returned: the uv maps through it), `corner` (that vertex
 * in world pixels about the pose position, `spritePlace(unit) * size`
 * with the screen-size clamp in `size`), `center` (the sprite's
 * world position), `rot` (its rotation) and `clampScale` (the clamp's
 * scale, 1 without one) as locals, and the record's iUv, iTint, iAtlas
 * and iOutline as `in`s. Compose it after your own placement. It places
 * the corner along spriteAxes(rot) (spritePoseSource), so a node layer's
 * skew shears it; it declares the locals `axisX` and `axisY`.
 */
// The placement half of SPRITE_VERTEX_BODY: `corner` along spriteAxes(rot)
// about `center`, through the camera mapping into gl_Position. The skinned
// stage (skinnedVertex) places with it too, so a skeleton maps as the
// sprites beside it do.
const SPRITE_PLACE_BODY = glsl`
    vec2 axisX;
    vec2 axisY;
    spriteAxes(rot, axisX, axisY);
    vec2 world = center + corner.x * axisX + corner.y * axisY;
    vec2 view = (world - uCamera.xy) * uCamera.zw;
    vec2 screen = uCameraRot.zw + vec2(view.x * uCameraRot.x - view.y * uCameraRot.y, view.x * uCameraRot.y + view.y * uCameraRot.x);
    // World and clip are both y-down, so the mapping carries no flip.
    gl_Position = vec4(screen / uViewport * 2.0 - 1.0, 0.0, 1.0);
`

export const SPRITE_VERTEX_BODY = glsl`
    ${SPRITE_PLACE_BODY}
    vUv = mix(iUv.xy, iUv.zw, unit + 0.5);
    vFrame = iUv;
    vTint = iTint;
    vAtlas = int(iAtlas.x);
    vOutlineColor = iOutline;
    // World pixels to screen pixels: the camera zoom, and the clamp the
    // quad itself scaled by.
    vOutlinePx = iAtlas.y * uCamera.z * clampScale;
`

/** The GLSL type a vertex format feeds (its kind and component count):
 * `float`/`vec2`/`vec3`/`vec4` for the float and normalized formats,
 * `uint`/`uvec*` for uint*, `int`/`ivec*` for sint*. */
export function attributeType(format: VertexFormat): string {
  let codec = VERTEX_FORMATS[format]
  let prefix = codec.kind === "float" ? "" : codec.kind === "uint" ? "u" : "i"
  if (codec.components === 1) return codec.kind === "float" ? "float" : codec.kind === "uint" ? "uint" : "int"
  return `${prefix}vec${codec.components}`
}

/** The varying the stock vertex stage forwards an instance attribute
 * as: `iFoo` becomes `vFoo` (flat, the record's exact value). An
 * attribute not named `i` plus a capital has no forwarded name and
 * throws - the layer's own records follow the same convention. */
export function forwardedName(name: string): string {
  if (!/^i[A-Z]/.test(name)) throw new Error(`an instance attribute the stock stage forwards is named iSomething (forwarded as vSomething), got '${name}'`)
  return "v" + name.slice(1)
}

/**
 * The stock vertex stage, for every layer kind: the record's pose
 * (iPos, iRot, iScale - the core's pose record or the records layer's
 * fields, by name) placing spriteCorner's vertex (the unit quad's corner,
 * or a hull layer's pushed mesh point) through spritePlace (the anchor,
 * the trim and the flips) under the screen-size clamp, then
 * SPRITE_VERTEX_BODY; a zero-size sprite leaves first, at
 * SPRITE_NOWHERE (spriteDrawsNothing). `forwards` are a material's own instance
 * attributes (its instanceBuffers'), each declared as an `in` and
 * forwarded unchanged as a flat varying (forwardedName: `iPalette` ->
 * `vPalette`), which is how the stock material's `surface` reads a
 * per-sprite style record. The tier-1 custom look pairs its own stage
 * with unlitFragment(); a wobble, a wind sway or a billboard-style
 * effect is this stage with its placement changed.
 */
export function unlitVertex(forwards: readonly VertexAttribute[] = []): string {
  let ins = ""
  let outs = ""
  let writes = ""
  for (let attr of forwards) {
    let type = attributeType(attr.format)
    let varying = forwardedName(attr.name)
    ins += `in ${type} ${attr.name};\n  `
    outs += `flat out ${type} ${varying};\n  `
    writes += `${varying} = ${attr.name};\n    `
  }
  return glsl`
  in vec2 iPos;
  in float iRot;
  in vec2 iScale;
  in vec4 iUv;
  in vec4 iTint;
  in vec2 iScreenPx;
  in vec2 iAtlas;
  in vec4 iOutline;
  ${ins}${outs}${SPRITE_VARYINGS}
  ${SCREEN_SIZE_GLSL}
  void main() {
    float clampScale = screenSizeScale(spriteClampSide(iScale), uCamera.z, iScreenPx);
    vec2 size = iScale * clampScale;
    if (spriteDrawsNothing(size)) {
      gl_Position = SPRITE_NOWHERE;
      return;
    }
    vec2 unit = spriteCorner(spriteQuadSize(size), uCamera.z, iAtlas.y * uCamera.z * clampScale, iUv);
    vec2 corner = spritePlace(unit) * size;
    vec2 center = iPos;
    float rot = iRot;
    ${writes}${SPRITE_VERTEX_BODY}
  }
`
}

/** The stock vertex stage with nothing forwarded: unlitVertex(). */
export const SPRITE_VERTEX = unlitVertex()

// A part whose slot visibility is under this hides: a crossfade between
// two attachments shows one part, never two, past its midpoint.
const PART_VISIBLE_MIN = 0.5

// The sprite record's fields the skinned stage reads: its tint and its
// screen-size clamp.
const SKINNED_SPRITE_FIELDS = ["iTint", "iScreenPx"]

/** The fields of the sprite record (SPRITE_ATTRIBUTES) the skinned stage
 * reads, at their offsets in it: a skeleton's pipeline declares exactly
 * these, with the record's stride, so its draw spends the attribute
 * locations it uses and no more. */
export const SKINNED_SPRITE_ATTRIBUTES: VertexAttribute[] = SPRITE_ATTRIBUTES.flatMap((attr, i) => {
  if (!SKINNED_SPRITE_FIELDS.includes(attr.name)) return []
  let offset = SPRITE_ATTRIBUTES.slice(0, i).reduce((n, a) => n + VERTEX_FORMATS[a.format].bytes, 0)
  return [{ ...attr, offset }]
})

/** The skinned stage's own vertex attributes: the skeleton vertex's. */
const SKINNED_VERTEX_ATTRIBUTE_COUNT = SKELETON_VERTEX_LAYOUT.length

/** The active vertex attributes the stock skinned stage reads before a
 * material's own: the pose record's, the sprite record's it takes, and
 * the skeleton vertex's. */
export const SKINNED_ATTRIBUTE_COUNT = POSE_ATTRIBUTES.length + SKINNED_SPRITE_ATTRIBUTES.length + SKINNED_VERTEX_ATTRIBUTE_COUNT

/**
 * The stock SKINNED vertex stage: what a skeleton (addSkeleton) draws its
 * parts with, in place of its place sprite in the layer's order, under the
 * layer material's fragment stage. A node-layer stage: the layer prepends
 * spritePoseSource(true) (the pose record's skew and clamp side, iSkewSide) and the quad
 * corner source (whose `aPos` is the skeleton vertex's position, its
 * SPRITE_NOWHERE and spriteDrawsNothing), and the skin GLSL is core's
 * (SKIN_DECLS, SKIN_MATRIX from @solidrt/core/shaders).
 *
 * Its inputs: the host's pose record (iPos, iRot, iScale, iSkewSide) and the
 * sprite record's iTint and iScreenPx; the skeleton vertex aPos (skeleton
 * pixels, rest pose), aUv and aFrame (page pixels: the sample point and
 * the part's frame rect, the fragment set's clamp), aJoints and aWeights (four bones each, SKIN_DECLS) and
 * aPart (the slot row, the visibility texel with SKELETON_ADDITIVE_FLAG on
 * an additive slot, the visibility component, the atlas page); uniforms
 * `uBones` (the bone palette, rows anchored on the skeleton's group),
 * `uSlots` (one row per slot: its tint texel, then one visibility per
 * attachment), `uBoundSize` (the place sprite's size in skeleton pixels)
 * and `uPages` (per page the layer's atlas index and one over the page's
 * width and height, which take aUv and aFrame to normalized UVs). 12 active
 * attributes before `forwards`, a material's own instance attributes,
 * forwarded as unlitVertex forwards them.
 *
 * A zero-size place sprite (a hidden skeleton on a layer that does not
 * cull) and a part whose slot visibility is under PART_VISIBLE_MIN leave
 * at SPRITE_NOWHERE. The bone blend gives the vertex in the group's frame;
 * over uBoundSize and times the place sprite's drawn size (its world
 * scale times the bound, a mirror included, and the screen-size clamp) it
 * is the corner the sprites' own placement maps, so a skeleton under a
 * sheared group draws sheared. The tint is the record's times the slot's;
 * an additive slot writes its colour premultiplied with alpha 0, which
 * adds under the layer's alpha blend. The z column of a bone row is
 * fetched with the rest (SKIN_DECLS reads a whole mat4) and meets a zero.
 * The visibility component is picked with a mask and `dot`, never a
 * dynamic index into a vector (okf/notes/gpu-driver-faults.md, chromium
 * 320 and angle removeDynamicIndexingOfSwizzledVector). The stage never
 * reads `gl_VertexID` (our find "attribute reflection lists two nameless
 * attributes", Adreno 610).
 */
export function skinnedVertex(forwards: readonly VertexAttribute[] = []): string {
  let ins = ""
  let outs = ""
  let writes = ""
  for (let attr of forwards) {
    let type = attributeType(attr.format)
    let varying = forwardedName(attr.name)
    ins += `in ${type} ${attr.name};
  `
    outs += `flat out ${type} ${varying};
  `
    writes += `${varying} = ${attr.name};
    `
  }
  return glsl`
  in vec2 iPos;
  in float iRot;
  in vec2 iScale;
  in vec4 iTint;
  in vec2 iScreenPx;
  in vec2 aUv;
  in vec4 aFrame;
  in uvec4 aPart;
  uniform sampler2D uSlots;
  uniform vec2 uBoundSize;
  uniform vec3 uPages[${MAX_SKELETON_PAGES}];
  ${ins}${outs}${SPRITE_VARYINGS}
  ${SCREEN_SIZE_GLSL}
  ${SKIN_DECLS}
  void main() {
    // The place sprite's clamp, taken exactly as unlitVertex takes it.
    float clampScale = screenSizeScale(spriteClampSide(iScale), uCamera.z, iScreenPx);
    vec2 size = iScale * clampScale;
    if (spriteDrawsNothing(size)) {
      gl_Position = SPRITE_NOWHERE;
      return;
    }
    int row = int(aPart.x);
    vec4 shown = texelFetch(uSlots, ivec2(int(aPart.y & ${SKELETON_ADDITIVE_FLAG - 1}u), row), 0);
    vec4 pick = vec4(equal(uvec4(aPart.z), uvec4(0u, 1u, 2u, 3u)));
    if (dot(shown, pick) < ${PART_VISIBLE_MIN.toFixed(2)}) {
      gl_Position = SPRITE_NOWHERE;
      return;
    }
    ${SKIN_MATRIX}
    vec2 bound = (skin * vec4(aPos, 0.0, 1.0)).xy;
    vec2 corner = bound / uBoundSize * size;
    vec2 center = iPos;
    float rot = iRot;
    ${SPRITE_PLACE_BODY}
    vec4 tint = iTint * texelFetch(uSlots, ivec2(0, row), 0);
    if ((aPart.y & ${SKELETON_ADDITIVE_FLAG}u) != 0u) tint = vec4(tint.rgb * tint.a, 0.0);
    vec3 page = uPages[int(aPart.w)];
    vUv = aUv * page.yz;
    vFrame = aFrame * page.yzyz;
    vTint = tint;
    vAtlas = int(page.x);
    vOutlineColor = vec4(0.0);
    vOutlinePx = 0.0;
    ${writes}
  }
`
}

/** The sampler uniform of atlas `i` in a layer's program. */
export function atlasUniform(i: number): string {
  return `uAtlas${i}`
}

/** The texture bindings of a layer's atlases, by sampler uniform: what
 * every target drawing with the layer's pipeline binds (a material's own
 * textures merge over them). */
export function atlasBindings(atlases: readonly TextureId[]): TextureBindings {
  let out: TextureBindings = {}
  atlases.forEach((texture, i) => (out[atlasUniform(i)] = texture))
  return out
}

/**
 * The fragment SET of a layer over its atlases - what the layer prepends
 * to its material's fragment, so every look is written over it:
 *
 * - the varyings (SPRITE_VARYINGS' `in` side), one `uniform sampler2D
 *   uAtlasN` per atlas, and `uniform vec4 uTint`, the LAYER tint
 *   (multiplied over the per-instance vTint by the stock fragment;
 *   identity [1, 1, 1, 1] - GLSL uniforms default to ZERO, so every
 *   target creation pins it explicitly or everything renders
 *   transparent black);
 * - `struct Sprite { vec4 color; vec2 uv; vec4 frame; vec4 tint; int
 *   atlas; }`: the contract. `color` is the stock result for the
 *   fragment, premultiplied, before the layer tint: the atlas texel
 *   times the instance tint for a colour atlas, the decoded field (the
 *   tint as the fill, the outline around it) for a distance-field one;
 *   `uv` the sample uv, `frame` the frame's UV rect, `tint` the
 *   instance tint, `atlas` the sampler index;
 * - `Sprite spriteOf()`: fills the struct for this fragment. Takes the
 *   uv derivatives first, in main's uniform control flow, so the mip
 *   footprint is the quad's own and the lookup inside the per-instance
 *   branch is well defined (an implicit-derivative texture() in
 *   non-uniform control flow is not); a custom main calls it first;
 * - `vec4 spriteSample(vec2 uv)`: the stock result at another uv of the
 *   fragment's own atlas - the pick, the frame clamp, the field decode,
 *   the tint - for scrolling and distortion. The clamp into the frame
 *   still applies, so a wrap is `fract` in frame space:
 *   `spriteSample(mix(s.frame.xy, s.frame.zw, fract(t)))`.
 *
 * The sample is clamped to its frame, pulled in by half a texel of ITS
 * atlas: a quad at a fractional position lands edge samples so close to
 * the frame's edge that a linear tap (and float interpolation under
 * nearest) reaches the cell next door, painting a one-texel line of the
 * neighbour along the sprite's edge. The clamp keeps the quad's texel
 * mapping 1:1 and only moves those edge samples onto the edge texel, so
 * touching cells do not bleed and no gutter is needed at mip level 0.
 * It cannot help a mip chain, whose texels straddle the cell edge before
 * sampling - that is extrude.ts. min/max because a flipped frame stores
 * its UVs swapped, and the inner min/max because a sub-texel frame would
 * otherwise hand clamp() a lower bound above its upper one. The tap is
 * textureGrad over the derivatives spriteOf took, so a clamped uv (a
 * zero derivative along the clamped axis, which would pick a sharper
 * level along every edge) never decides the level.
 *
 * A distance-field atlas yields the instance tint as the fill,
 * anti-aliased over one screen pixel: the field's range mapped through
 * the quad's texel footprint gives the screen pixels per field unit
 * (floored at 1, so a glyph far below its texel size fades instead of
 * vanishing), the median of rgb is the edge, and when the instance
 * carries an outline the true field in alpha, pushed out by the
 * outline's screen pixels, is the outer edge of the outline. Fill and
 * outline each cover their own share of a pixel, at their own alpha: the
 * outline never shows through the fill, and a transparent tint leaves the
 * outline alone. A text run draws a glyph from two records, so that the
 * outlines of all its glyphs lie under all its letters: a negative width is
 * the outline alone, a negative outline alpha the letter alone. The two add
 * up to what one record draws, with no seam: the letter lets `1 - alpha` of
 * what lies under it through, so the outline record divides its share by that
 * (`covers`: a material that blends source-over; under "add" the two add up
 * as they are, and a run throws under any other blend). It knows the tint and
 * the layer tint. Where a surface fades the letter further, a pixel on the
 * letter's edge gets up to a quarter more outline.
 *
 * On a HULL layer (`hull`) spriteOf also discards a fragment outside the
 * frame rect: the vertex stage's push may leave the frame quad
 * (spriteCornerSource), and clamping the vertices instead could cut a
 * corner the unclamped polygon covered. The discard follows the
 * derivatives, so they stay in uniform control flow.
 */
export function spriteSource(atlases: readonly AtlasShading[], hull = false, covers = true): string {
  if (!Array.isArray(atlases) || atlases.length === 0) throw new Error(`spriteSource: atlases must be a non-empty list, got ${JSON.stringify(atlases)}`)
  let samplers = ""
  atlases.forEach((_, i) => (samplers += `uniform sampler2D ${atlasUniform(i)};\n  `))
  let shade = (i: number) => {
    let sdf = atlases[i]!.sdf
    if (sdf === undefined) return `spriteTap(${atlasUniform(i)}, uv) * vTint`
    if (!(typeof sdf.range === "number" && sdf.range > 0 && Number.isFinite(sdf.range))) {
      throw new Error(`spriteSource: atlases[${i}].sdf.range must be a positive number, got ${sdf.range}`)
    }
    return `spriteField(${atlasUniform(i)}, ${sdf.range.toFixed(2)}, uv)`
  }
  let cases = ""
  atlases.forEach((_, i) => (cases += `case ${i}: return ${shade(i)};\n      `))
  let pick =
    atlases.length === 1
      ? `return ${shade(0)};`
      : `switch (vAtlas) {
      ${cases}default: return ${shade(0)};
    }`
  return glsl`
  in vec2 vUv;
  flat in vec4 vFrame;
  in vec4 vTint;
  flat in int vAtlas;
  flat in vec4 vOutlineColor;
  flat in float vOutlinePx;
  ${samplers}uniform vec4 uTint;

  struct Sprite {
    vec4 color;
    vec2 uv;
    vec4 frame;
    vec4 tint;
    int atlas;
  };

  // The quad's uv footprint per screen pixel, taken once by spriteOf in
  // uniform control flow; every tap of this fragment uses it.
  vec2 spriteDx;
  vec2 spriteDy;

  vec4 spriteTap(sampler2D atlas, vec2 uv) {
    vec2 halfTexel = 0.5 / vec2(textureSize(atlas, 0));
    vec2 lo = min(vFrame.xy, vFrame.zw) + halfTexel;
    vec2 hi = max(vFrame.xy, vFrame.zw) - halfTexel;
    return textureGrad(atlas, clamp(uv, min(lo, hi), max(lo, hi)), spriteDx, spriteDy);
  }

  float spriteMedian3(vec3 v) {
    return max(min(v.r, v.g), min(max(v.r, v.g), v.b));
  }

  // Screen pixels per field unit (0..1 spans the range): the range in
  // texels over the quad's texel footprint per screen pixel, floored at
  // one so a minified glyph fades rather than aliasing away.
  float spriteScreenPxRange(sampler2D atlas, float range) {
    vec2 unitRange = vec2(range) / vec2(textureSize(atlas, 0));
    vec2 screenTexSize = vec2(1.0) / (abs(spriteDx) + abs(spriteDy));
    return max(0.5 * dot(unitRange, screenTexSize), 1.0);
  }

  // Below this the letter hides what is under it: the quotient would be 0/0.
  const float OUTLINE_LET_THROUGH_MIN = 0.001;

  vec4 spriteField(sampler2D atlas, float range, vec2 uv) {
    vec4 t = spriteTap(atlas, uv);
    float px = spriteScreenPxRange(atlas, range);
    float fill = clamp((spriteMedian3(t.rgb) - 0.5) * px + 0.5, 0.0, 1.0);
    vec4 color = vec4(vTint.rgb, 1.0) * (vTint.a * fill);
    if (vOutlinePx != 0.0) {
      // The field ends half a range out, and the outer edge needs half a
      // pixel of it: a wider reach would fill the cell to its corners.
      float reach = min(abs(vOutlinePx), 0.5 * px - 0.5);
      float outer = clamp((t.a - 0.5) * px + reach + 0.5, 0.0, 1.0);
      vec4 outline = vec4(vOutlineColor.rgb, 1.0) * (abs(vOutlineColor.a) * (max(fill, outer) - fill));
      // The outline record and the letter record of a text run's glyph.
      if (vOutlinePx < 0.0) return outline${covers ? " / max(1.0 - vTint.a * uTint.a * fill, OUTLINE_LET_THROUGH_MIN)" : ""};
      if (vOutlineColor.a < 0.0) return color;
      color += outline;
    }
    return color;
  }

  vec4 spriteSample(vec2 uv) {
    ${pick}
  }

  Sprite spriteOf() {
    spriteDx = dFdx(vUv);
    spriteDy = dFdy(vUv);
    ${hull ? "if (any(lessThan(vUv, min(vFrame.xy, vFrame.zw))) || any(greaterThan(vUv, max(vFrame.xy, vFrame.zw)))) discard;" : ""}
    return Sprite(spriteSample(vUv), vUv, vFrame, vTint, vAtlas);
  }
`
}

/** The options of the stock fragment: the tier-2 slot. */
export type UnlitSourceOptions = {
  /** GLSL at file scope, after the layer's set and before main:
   * uniforms (each a layer param - `params` on the layer or
   * `layer.setParams` - or a material texture) and helper functions. */
  prelude?: string
  /** GLSL declaring `void surface(inout Sprite s)`, called with the
   * struct filled (spriteOf) and before the layer tint: rewrite
   * `s.color` or `discard`. */
  surface?: string
  /** The instance attributes the stock vertex stage forwards
   * (unlitVertex's `forwards`): declared here as the matching flat
   * varyings, so the prelude and the surface read `vFoo` for a record's
   * `iFoo`. */
  forwards?: readonly VertexAttribute[]
}

/**
 * The stock fragment over the layer's set (spriteSource, which the layer
 * prepends): the sprite's stock colour, through the surface slot when
 * one is given, times the layer tint. `unlit()` compiles exactly this;
 * the tier-1 custom look pairs it with a vertex stage of its own.
 */
export function unlitFragment(o: UnlitSourceOptions = {}): string {
  let ins = ""
  for (let attr of o.forwards ?? []) ins += `flat in ${attributeType(attr.format)} ${forwardedName(attr.name)};\n  `
  return glsl`
  ${ins}${o.prelude ?? ""}
  ${o.surface ?? ""}
  void main() {
    Sprite s = spriteOf();
    ${o.surface ? "surface(s);" : ""}
    fragColor = s.color * uTint;
  }
`
}
