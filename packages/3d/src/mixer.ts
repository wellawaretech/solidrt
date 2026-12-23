// Clip playback for models: `createMixer(model)` plays the model's baked
// animation clips (`model.clips`) through the clip mixer of @solidrt/core
// (`createClipMixer`: layers, masks, crossfades, sync groups, markers and
// curves over the spatial core's rig; its header has the blend model).
// This face describes a model, or a rig over any scene nodes, to that
// engine, and adds what is a 3d model's own: root motion and curve routes
// into a mesh's or a scene's params. Playing requires the model to be IN A
// SCENE (the rig binds live arena nodes); removing it drops the rig and
// its players, and a re-added model plays again from play(). Your onFrame
// is the post-animation hook: it reads freshly posed joints
// (getTransform) and may overwrite them, last write wins, palettes and
// uModel following at the frame's flush.
//
// Root motion: a locomotion clip translates its root, which is what a game
// consumes to move the character and what sends a viewer's model through
// the lens. Every animation system grows the switch (Unity's
// applyRootMotion, Godot's root_motion_track); here it is `inPlace`, per
// play, automatic by default: a clip whose root position track ends
// somewhere else than it began (NET DRIFT, not how far it wanders - a
// taunt roams and returns and must not be pinned or the slide moves into
// the feet) plays in place. The strip is baked, not hooked: the in-place
// form of a clip is a second core clip whose root x/z sit at the first
// key and whose y is rebased onto the root's rest height (the bob
// survives), so it costs nothing per frame and blends like any clip. A
// mixer `rootHeight` rebases every clip the same way without the pin,
// for exports whose clips ride at another baseline than the rest pose.
// A game wants the opposite of a viewer: the travel kept, but moved from
// the root joint onto the character. `rootMotion` does that through the
// core: every clip plays fully pinned while the core samples the AUTHORED
// root track at the player's time and hands the per-advance delta on,
// weighted by the player's EFFECTIVE weight (its own times its layer's
// times the root's mask share: a legs-only base keeps the travel, an
// upper-body override contributes none, an additive player never does) -
// "apply" adds it to the model node itself (Unity's applyRootMotion),
// "report" leaves it in `rootDelta()` for a controller to spend.


import * as spatial from "flux:spatial"
import type { NodeId, PlayerId } from "flux:spatial"
import { on } from "sol:events"
import { channelElements, createClipMixer, sampleChannel } from "@solidrt/core"
import type { Clip, ClipChannel, ClipMixer, ClipMixerOptions, ClipPlayOptions } from "@solidrt/core"
import { clipVariant, coreClip, registerClip } from "@solidrt/core/internal"
import type { Vec3 } from "./math.ts"
import type { Mesh } from "./mesh.ts"
import type { Model } from "./model.ts"
import type { CurveBinding, SceneNode } from "./node.ts"
import type { Scene } from "./scene.ts"

/** The core mixer's play options, and the root pin of a model's clip. */
export type MixerPlayOptions = ClipPlayOptions & {
  /** Strip the root's travel so the model stays put (its x/z pinned at the
   * clip's first key, its height rebased onto the rest pose). Unset picks
   * per clip: a root track with net drift plays in place, one without
   * plays as authored. */
  inPlace?: boolean
}

export type RootMotionMode = "apply" | "report"

/** The core mixer's options, and a model's root motion. */
export type MixerOptions = ClipMixerOptions & {
  /** Rebase EVERY clip's root height so its first key lands here, pinned
   * or not - for an export whose clips ride at a different baseline than
   * its rest pose. Unset, only in-place clips rebase, onto the root's
   * rest position. */
  rootHeight?: number
  /** Keep the clips' root travel and move it off the root joint: every
   * clip plays in place (its root held, its yaw held) and the authored
   * root tracks' per-frame delta goes to the model - "apply" moves and
   * turns the model node, "report" accumulates it in `rootDelta()` for
   * the app to apply. The object form adds `up` (the root's parent-space
   * up axis, default +y) and `vertical: "pose"` to keep the height in
   * the pose (only the horizontal travel is delivered - for a controller
   * that owns gravity; Unity's bake-into-pose Y). Unset, travelling
   * clips are simply pinned (`inPlace`); `inPlace` is ignored while this
   * is set. */
  rootMotion?: RootMotionMode | { mode: RootMotionMode; up?: Vec3; vertical?: "travel" | "pose" }
}

/** A rig over any scene nodes, for clips authored in code: `nodes` are
 * the slots the clips' channels index (`ClipChannel.node`), `root` the
 * node whose time scale the rig runs at and whose scene membership it
 * follows, `rest` the pose the layers compose over, declared on the
 * nodes (default: a node's declared rest, else its pose when the rig
 * is made). */
export type RigSpec = {
  root: SceneNode
  nodes: SceneNode[]
  clips: Clip[]
  rest?: { position: Vec3; quaternion: [number, number, number, number]; scale: Vec3 }[]
}

/** A model's mixer: the core mixer (`ClipMixer` of @solidrt/core) with a
 * model's root motion and curve routes. */
export type Mixer = ClipMixer<MixerPlayOptions> & {
  /** Whether a clip's root track drifts (what `inPlace` defaults to). */
  travels(name: string): boolean
  /** The root travel accumulated since the last call (zero without
   * `rootMotion`): the translation in the model's local frame (its
   * current facing) and the yaw in radians (a turn about the up axis).
   * A controller reads it once per frame and moves the character by it;
   * under "apply" it is what the core already applied to the model node. */
  rootDelta(): { position: [number, number, number]; yaw: number }
  /** Route a curve into a scalar param of a mesh's material (every entry
   * the mesh draws with it: a clip drives an opacity or a glow with no
   * JS per frame), or into a scene-wide param (`scene.setParams`'s,
   * uExposure among them) with a Scene instead of a mesh. Written at
   * the flush whenever the value changed; kept across scene re-enters.
   * `unbindCurve` removes it. */
  bindCurve(name: string, target: Mesh | Scene, param: string): void
  unbindCurve(name: string, target: Mesh | Scene, param: string): void
}

// Net root x/z drift, as a fraction of the model's rest height, above
// which a clip counts as travelling. Measured on a stock rig: run cycles
// net 3-4 heights, every idle and taunt under 0.03 - the two sit far apart
// on either side of this.
const ROOT_DRIFT_RATIO = 0.25
// Keys per second a cubic rotation track is resampled to before its yaw
// is held: a per-key twist is not a constant the Hermite tangents could
// carry, so the curve is flattened to linear keys at this rate first.
const YAW_HOLD_RESAMPLE_HZ = 60
// The default up axis: the turn axis and the height axis of a root.
const UP_Y: Vec3 = [0, 1, 0]

// The core's root motion reports (emitted before each frame's JS), routed
// back to the owning mixer by player id.
const PLAYER_ROOTS = new Map<number, (x: number, y: number, z: number, yaw: number) => void>()
on("spatialRootMotion", (event: { player: number; x: number; y: number; z: number; yaw: number }) => {
  PLAYER_ROOTS.get(event.player)?.(event.x, event.y, event.z, event.yaw)
})

/** The clip's root position channel: the one on the topmost node any
 * position channel targets (the table is pre-order, so lowest index is
 * topmost), provided the clip animates something BENEATH that node too -
 * a clip translating one lone joint has no root, so a sliding prop or a
 * test track is never pinned as travel. Null for a clip with no root. */
function rootChannel(clip: Clip, entries: { node: SceneNode }[]): ClipChannel | null {
  let root: ClipChannel | null = null
  for (let c of clip.channels) {
    if (c.path === "position" && (root === null || c.node < root.node)) root = c
  }
  if (root === null) return null
  let top = entries[root.node]?.node
  if (top === undefined) return root
  let under = (n: SceneNode | undefined): boolean => {
    for (let p = n?.parent ?? null; p !== null; p = p.parent) if (p === top) return true
    return false
  }
  return clip.channels.some((c) => c.node !== root.node && under(entries[c.node]?.node)) ? root : null
}

/** The root's rotation channel, if the clip turns the root at all. */
function rootRotation(clip: Clip, root: ClipChannel): ClipChannel | null {
  return clip.channels.find((c) => c.node === root.node && c.path === "rotation") ?? null
}

/** A quaternion's twist about the unit axis `up`, in radians: the
 * swing-twist split, exact under any lean. */
function twistOf(x: number, y: number, z: number, w: number, up: Vec3): number {
  let along = x * up[0] + y * up[1] + z * up[2]
  let a = 2 * Math.atan2(along, w)
  if (a > Math.PI) a -= 2 * Math.PI
  else if (a < -Math.PI) a += 2 * Math.PI
  return a
}

/** The rotation of `angle` radians about the unit axis `up`. */
function axisQuat(up: Vec3, angle: number): [number, number, number, number] {
  let s = Math.sin(angle / 2)
  return [up[0] * s, up[1] * s, up[2] * s, Math.cos(angle / 2)]
}

/** A cubic channel flattened to linear keys at YAW_HOLD_RESAMPLE_HZ (a
 * linear or step channel is returned as is). */
function linearized(c: ClipChannel, duration: number): ClipChannel {
  if (c.interpolation !== "cubic") return c
  let elements = channelElements(c)
  let keys = Math.max(2, Math.ceil(duration * YAW_HOLD_RESAMPLE_HZ) + 1)
  let times = new Float32Array(keys)
  let values = new Float32Array(keys * elements)
  let out: number[] = []
  for (let k = 0; k < keys; k++) {
    let t = (k / (keys - 1)) * duration
    times[k] = t
    sampleChannel(c, t, out)
    for (let e = 0; e < elements; e++) values[k * elements + e] = out[e]!
  }
  return { ...c, interpolation: "linear", times, values }
}

/** The rotation channel with its twist about `up` held at the first
 * key's: each key is pre-multiplied by the twist that undoes its own
 * turn, so the lean and pitch of the pose survive and only the turn is
 * gone. Cubic tracks are linearized first. */
function holdYaw(rotation: ClipChannel, duration: number, up: Vec3): ClipChannel {
  let c = linearized(rotation, duration)
  let src = c.values
  let values = Float32Array.from(src)
  let yaw0 = twistOf(src[0]!, src[1]!, src[2]!, src[3]!, up)
  for (let k = 0; k < values.length; k += 4) {
    let x = src[k]!, y = src[k + 1]!, z = src[k + 2]!, w = src[k + 3]!
    let [ax, ay, az, aw] = axisQuat(up, yaw0 - twistOf(x, y, z, w, up))
    // a * q
    values[k] = aw * x + ax * w + ay * z - az * y
    values[k + 1] = aw * y - ax * z + ay * w + az * x
    values[k + 2] = aw * z + ax * y - ay * x + az * w
    values[k + 3] = aw * w - ax * x - ay * y - az * z
  }
  return { ...c, values }
}

// Floats per key and the value's offset within a key: a key's value sits
// at [in, value, out] for cubic keys; rotations are four floats.
function keyLayout(c: ClipChannel): { stride: number; mid: number } {
  let elements = channelElements(c)
  let cubic = c.interpolation === "cubic"
  return { stride: cubic ? elements * 3 : elements, mid: cubic ? elements : 0 }
}

/** Net horizontal travel of the root track (last key minus first, the
 * component along `up` removed). */
function rootDrift(c: ClipChannel, up: Vec3): number {
  let { stride, mid } = keyLayout(c)
  let v = c.values
  let last = v.length - stride + mid
  let d = [v[last]! - v[mid]!, v[last + 1]! - v[mid + 1]!, v[last + 2]! - v[mid + 2]!]
  let rise = d[0]! * up[0] + d[1]! * up[1] + d[2]! * up[2]
  return Math.hypot(d[0]! - rise * up[0], d[1]! - rise * up[1], d[2]! - rise * up[2])
}

// How a root variant treats the root's travel: "free" keeps it (height
// rebase only), "horizontal" holds the travel across `up` at the first
// key (the bob survives), "all" holds every axis; `yaw` holds the root's
// twist about `up` too (the rootMotion forms: the travel goes to the
// model).
type RootPin = { axes: "free" | "horizontal" | "all"; yaw: boolean }

/** A root-corrected form of the clip: the root position channel with its
 * height rebased so the first key lands on `height` along `up` and, per
 * `pin`, its travel held at the first key (cubic tangents projected the
 * same way); the root rotation channel with its yaw held when asked;
 * every other channel shared as is. Registered once per (pin, height,
 * up) and cached on the clip. */
function rootVariant(clip: Clip, root: ClipChannel, pin: RootPin, height: number, up: Vec3): number {
  let key = "root:" + pin.axes + (pin.yaw ? "+yaw" : "") + ":" + height + ":" + up.join(",")
  return clipVariant(clip, key, () => {
    let { stride, mid } = keyLayout(root)
    let src = root.values
    let values = Float32Array.from(src)
    let first = [src[mid]!, src[mid + 1]!, src[mid + 2]!]
    let firstRise = first[0]! * up[0] + first[1]! * up[1] + first[2]! * up[2]
    let shift = height - firstRise
    // The part of a travel vector a pin keeps: all of it, only its rise
    // along up, or none.
    let kept = (d: number[]): number[] => {
      if (pin.axes === "free") return d
      if (pin.axes === "all") return [0, 0, 0]
      let rise = d[0]! * up[0] + d[1]! * up[1] + d[2]! * up[2]
      return [rise * up[0], rise * up[1], rise * up[2]]
    }
    for (let k = 0; k < values.length; k += stride) {
      let travel = kept([src[k + mid]! - first[0]!, src[k + mid + 1]! - first[1]!, src[k + mid + 2]! - first[2]!])
      for (let e = 0; e < 3; e++) values[k + mid + e] = first[e]! + travel[e]! + shift * up[e]!
      if (stride === 9) {
        let tin = kept([src[k]!, src[k + 1]!, src[k + 2]!])
        let tout = kept([src[k + 6]!, src[k + 7]!, src[k + 8]!])
        for (let e = 0; e < 3; e++) {
          values[k + e] = tin[e]!
          values[k + 6 + e] = tout[e]!
        }
      }
    }
    let rotation = pin.yaw ? rootRotation(clip, root) : null
    let channels = clip.channels.map((c) => (c === root ? { ...c, values } : c === rotation ? holdYaw(c, clip.duration, up) : c))
    return registerClip(clip, channels)
  })
}

/** What a mixer animates: a model, or a rig over any nodes. */
type Subject = {
  root: SceneNode
  entries: { name: string; node: SceneNode }[]
  clips: Clip[]
  /** The extent along up the travel classification measures against (0:
   * any net drift travels). */
  height: (up: Vec3) => number
  /** Whether the mixer frees the clips' core ids on dispose (a bare
   * rig's); a model's dispose frees its own. */
  ownsClips: boolean
}

function subjectOf(target: Model | RigSpec): Subject {
  if ("nodes" in target && "clips" in target && !("kind" in target)) {
    let spec = target as RigSpec
    if (spec.nodes.length === 0) throw new Error("createMixer: a rig needs at least one node")
    // A given rest pose becomes the nodes' declared rest (published at
    // every scene enter; now, when they are in one).
    spec.nodes.forEach((n, i) => {
      let r = spec.rest?.[i]
      if (r === undefined) return
      n._rest = Float64Array.from([...r.position, ...r.quaternion, ...r.scale])
      if (n._node !== null) spatial.setRest(n._node, n._rest)
    })
    return {
      root: spec.root,
      entries: spec.nodes.map((node, i) => ({ name: "node" + i, node })),
      clips: spec.clips,
      height: () => 0,
      ownsClips: true,
    }
  }
  let model = target as Model
  let extent = [model.bounds[3]! - model.bounds[0]!, model.bounds[4]! - model.bounds[1]!, model.bounds[5]! - model.bounds[2]!]
  return {
    root: model,
    entries: model.nodes,
    clips: model.clips,
    height: (up) => Math.abs(extent[0]! * up[0] + extent[1]! * up[1] + extent[2]! * up[2]),
    ownsClips: false,
  }
}

/**
 * A mixer over a model's clips (or over any nodes, with clips authored
 * in code: the RigSpec form). One mixer per model; make it where you
 * made the model. Playback is core-driven - nothing to call per frame.
 */
export function createMixer(target: Model | RigSpec, mixerOpts: MixerOptions = {}): Mixer {
  let subject = subjectOf(target)
  let rm = mixerOpts.rootMotion
  let rootMotion = rm === undefined ? null : typeof rm === "string" ? { mode: rm, up: UP_Y, vertical: "travel" as const } : { mode: rm.mode, up: rm.up ?? UP_Y, vertical: rm.vertical ?? ("travel" as const) }
  if (rootMotion !== null) {
    let len = Math.hypot(rootMotion.up[0], rootMotion.up[1], rootMotion.up[2])
    if (!(len > 0)) throw new Error("createMixer: rootMotion.up must not be zero")
    rootMotion.up = [rootMotion.up[0] / len, rootMotion.up[1] / len, rootMotion.up[2] / len]
  }
  let up = rootMotion?.up ?? UP_Y
  // Travelling is a property of the clip's baked data, classified once:
  // the horizontal drift against the model's extent along up.
  let driftLimit = ROOT_DRIFT_RATIO * subject.height(up)
  let travelling = new Map<Clip, boolean>()
  let travels = (clip: Clip): boolean => {
    let known = travelling.get(clip)
    if (known !== undefined) return known
    let root = rootChannel(clip, subject.entries)
    let result = root !== null && rootDrift(root, up) > driftLimit
    travelling.set(clip, result)
    return result
  }
  // The core clip a play uses: as authored unless the clip is pinned
  // (asked for, or it travels) or the mixer names a root height; a pin
  // rebases onto the rest height when no rootHeight is given, a
  // rootHeight rebases every clip whether pinned or not. Under rootMotion
  // the root and its yaw are held - the travel goes to the model - with
  // the height held too unless it stays in the pose.
  let rootCorrected = (clip: Clip, opts: MixerPlayOptions, additive: boolean): number => {
    let root = rootChannel(clip, subject.entries)
    if (root === null) return coreClip(clip)
    // An additive clip's deltas carry no travel by construction (a hit
    // reaction's hop stays in the pose), so it is never pinned unless
    // asked; under rootMotion its root is held like every clip's.
    let pin: RootPin =
      rootMotion !== null
        ? { axes: rootMotion.vertical === "pose" ? "horizontal" : "all", yaw: true }
        : { axes: (opts.inPlace ?? (additive ? false : travels(clip))) ? "horizontal" : "free", yaw: false }
    if (pin.axes === "free" && mixerOpts.rootHeight === undefined) return coreClip(clip)
    let entry = subject.entries[root.node]
    if (entry === undefined) throw new Error("createMixer: clip '" + clip.name + "' targets a missing node " + root.node)
    let rest = entry.node.position
    let restHeight = rest[0] * up[0] + rest[1] * up[1] + rest[2] * up[2]
    return rootVariant(clip, root, pin, mixerOpts.rootHeight ?? restHeight, up)
  }
  // Root motion, accumulated from the core's per-advance reports until
  // the app takes it.
  let rootAcc = { position: [0, 0, 0] as [number, number, number], yaw: 0 }
  // Curves routed into params: a mesh's through its scene (which applies
  // them to the mesh's entries), a scene's own as a target param. The
  // scene-level ones re-apply at every bind (the rig is new each time).
  type CurveRoute = { binding: CurveBinding; target: Mesh | Scene }
  let curveRoutes: CurveRoute[] = []
  let isMesh = (target: Mesh | Scene): target is Mesh => "geometry" in target
  let applySceneCurve = (route: CurveRoute, on: boolean): void => {
    let rig = mixer._rig
    if (rig === null || isMesh(route.target)) return
    if (on) spatial.bindCurveParam(rig, route.binding.curve, route.target.texture, route.binding.param)
    else spatial.unbindCurveParam(rig, route.binding.curve, route.target.texture)
  }
  let joints = new Map<SceneNode, number>(subject.entries.map((e, i) => [e.node, i]))

  let mixer = createClipMixer<MixerPlayOptions>(
    {
      noun: "model",
      liveHint: "in a scene (add() it first)",
      liveWhere: "in the scene",
      names: subject.entries.map((e) => e.name),
      clips: subject.clips,
      clock: () => subject.root._node,
      live() {
        let ids: NodeId[] = []
        for (let e of subject.entries) {
          if (e.node._node === null) return null
          // The core poses the joint: its JS mirror is stale from here on.
          e.node._native = true
          ids.push(e.node._node)
        }
        return ids
      },
      jointOf: (handle) => joints.get(handle as SceneNode) ?? -1,
      below(index) {
        let out: number[] = []
        let walk = (n: SceneNode): void => {
          for (let c of n.children) {
            let at = joints.get(c)
            if (at !== undefined) out.push(at)
            walk(c)
          }
        }
        let entry = subject.entries[index]
        if (entry !== undefined) walk(entry.node)
        return out
      },
      follow(hooks) {
        if (subject.root._bindings === null) subject.root._bindings = []
        subject.root._bindings.push(hooks)
        return () => {
          let list = subject.root._bindings
          let i = list === null ? -1 : list.indexOf(hooks)
          if (list !== null && i >= 0) list.splice(i, 1)
        }
      },
      ownsClips: subject.ownsClips,
      check(clip) {
        // A weights channel targets the node's weights register; its key
        // width must be the node's target count.
        for (let c of clip.channels) {
          if (c.path !== "weights") continue
          let entry = subject.entries[c.node]
          if (entry === undefined) throw new Error("play: clip '" + clip.name + "' targets a missing node " + c.node)
          let targets = entry.node._morph?.names.length ?? 0
          if (channelElements(c) !== targets) {
            throw new Error("play: clip '" + clip.name + "' has " + channelElements(c) + " weights per key for node '" + entry.name + "' with " + targets + " morph targets")
          }
        }
      },
      playClip: rootCorrected,
      started(clip, player, _layer, mode) {
        let root = rootMotion !== null && mode !== "additive" ? rootChannel(clip, subject.entries) : null
        if (root === null || rootMotion === null) return
        let anchor = rootMotion.mode === "apply" ? subject.root._node : null
        if (anchor !== null) subject.root._native = true
        let rotation = rootRotation(clip, root)
        let rotationIndex = rotation === null ? undefined : clip.channels.indexOf(rotation)
        spatial.bindRootMotion(player, coreClip(clip), clip.channels.indexOf(root), rotationIndex, anchor ?? undefined, {
          up: rootMotion.up,
          vertical: rootMotion.vertical === "travel",
        })
        PLAYER_ROOTS.set(player, (x, y, z, yaw) => {
          rootAcc.position[0] += x
          rootAcc.position[1] += y
          rootAcc.position[2] += z
          rootAcc.yaw += yaw
        })
      },
      ended(player: PlayerId) {
        PLAYER_ROOTS.delete(player)
      },
      bound() {
        for (let route of curveRoutes) {
          if (isMesh(route.target)) route.target._scene?._bindCurve(route.target, route.binding)
          else applySceneCurve(route, true)
        }
      },
    },
    { layers: mixerOpts.layers },
  ) as Mixer
  mixer.travels = (name) => {
    let clip = subject.clips.find((c) => c.name === name)
    if (clip === undefined) throw new Error("travels: no clip '" + name + "' (the model has: " + (subject.clips.map((c) => c.name).join(", ") || "none") + ")")
    return travels(clip)
  }
  mixer.rootDelta = () => {
    let out = rootAcc
    rootAcc = { position: [0, 0, 0], yaw: 0 }
    return out
  }
  mixer.bindCurve = (name, target, param) => {
    if (curveRoutes.some((r) => r.target === target && r.binding.curve === name && r.binding.param === param)) return
    let route: CurveRoute = { binding: { mixer, curve: name, param }, target }
    curveRoutes.push(route)
    if (isMesh(target)) target._scene?._bindCurve(target, route.binding)
    else applySceneCurve(route, true)
  }
  mixer.unbindCurve = (name, target, param) => {
    let at = curveRoutes.findIndex((r) => r.target === target && r.binding.curve === name && r.binding.param === param)
    if (at < 0) return
    let route = curveRoutes[at]!
    curveRoutes.splice(at, 1)
    if (isMesh(target)) target._scene?._unbindCurve(target, route.binding)
    else applySceneCurve(route, false)
  }
  return mixer
}
