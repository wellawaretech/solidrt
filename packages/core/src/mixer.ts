// The clip mixer's engine, shared by every package that plays baked clips
// over spatial nodes: @solidrt/3d's createMixer (a model, or a rig over any
// scene nodes) and @solidrt/2d's createMixer (a skeleton's bones and
// slots) are thin faces over createClipMixer. It drives the spatial core's
// RIG - the core's animation state for one subject (Unity's Animator,
// Godot's AnimationMixer, Unreal's AnimInstance): the joint table, the rest
// pose, ordered LAYERS, the players on them and the sync groups. Policy
// lives here at O(changes) - `play(name, { fadeMs })` crossfades by
// creating one player and writing fades on the others (the
// idle/walk/run/attack shape), a mask swap is one write, a blend space a
// few weight writes - while sampling, blending and the node writes are
// native, once per frame, BEFORE the frame's JS. So playback needs no
// frame loop at all, and an onFrame is the post-animation hook: it reads
// freshly posed joints and may overwrite them, last write wins. Playing
// requires the subject to be live (the rig binds live arena nodes);
// leaving drops the rig and its players, and a re-entered subject plays
// again from play().
//
// The blend, per joint and per layer in order: the base layer's players
// blend over the REST pose (their weights normalized when they sum to one
// or more; below one the rest shows through for the remainder, so a
// stop-with-fade fades to rest, and a player lacking a channel another
// player on its layer animates contributes rest for it - no snap when
// clips of different coverage crossfade); each higher "override" layer
// composes its own blend OVER the result by its weight times its mask's
// share per joint (an aim on the upper body over a walk); each "additive"
// layer adds its players' deltas (a flinch over whatever plays), the
// clips turned into deltas against a reference once, in core. A joint no
// player on any layer animates keeps its pose. A transition is a
// crossfade (two players sampled, fading past each other) or INERTIAL
// (Unreal's inertialization: the new clip at full weight at once, the
// offset from the previous pose decayed with its velocity on a quintic -
// one sample per frame, no cycle averaging, any discontinuity smoothed).
//
// What a face adds (3d's root motion and curve routes into a mesh's
// params) reaches the engine through the subject's hooks.

import * as spatial from "flux:spatial"
import type { MaskId, NodeId, PlayerId, RigId } from "flux:spatial"
import { on } from "sol:events"
import { channelElements } from "./clip"
import type { Clip, ClipChannel, ClipMarker } from "./clip"

export type ClipBlendKind = "crossfade" | "inertial"

/** A joint of the mask: a joint handle of the subject (a 3d scene node, a
 * 2d bone), its name, or either with `subtree` to take every joint under
 * it as well (the spine-up mask is one entry). */
export type ClipMaskEntry = object | string | { node: object | string; subtree?: boolean }

/** A bone mask (Unity's AvatarMask, Godot's filters, Unreal's blend
 * masks): `include` names the joints the layer or player affects (the
 * others get 0), `exclude` the ones it leaves alone (the others get 1);
 * with both, the included minus the excluded. `soft` gives joints a
 * share between the two (a 0.5 on the shoulder so the mask does not
 * crease, Unreal's per-bone blend weight). */
export type ClipMaskSpec = {
  include?: ClipMaskEntry[]
  exclude?: ClipMaskEntry[]
  soft?: { node: object | string; share: number }[]
}

export type ClipLayerOptions = {
  /** 0..1, ramped by setLayerWeight; default 1. */
  weight?: number
  /** "override" (default) composes the layer's blend over what is under
   * it; "additive" adds its players' deltas. */
  mode?: "override" | "additive"
  /** The joints the layer affects; absent = every joint. */
  mask?: ClipMaskSpec
}

/** What an additive clip's deltas are taken against: "first" (the
 * clip's own first frame, Three's referenceFrame 0, Unity's default),
 * "rest" (the subject's rest pose, Godot's Add nodes), or another clip at
 * a time. */
export type ClipAdditiveReferenceSpec = "first" | "rest" | { clip: string; time?: number }

export type ClipPlayOptions = {
  /** Repeat until something else plays. Defaults to true; false plays
   * once, holds the final pose and fires onFinish. */
  loop?: boolean
  /** Playback rate, 1 = as authored. */
  speed?: number
  /** The transition's length: with "crossfade" (the default blend) the
   * named clip fades in and every other clip on its layer fades out over
   * this window; with "inertial" the clip starts at full weight and the
   * pose's offset decays over it. 0 (the default) switches instantly. */
  fadeMs?: number
  /** How the transition blends; see fadeMs. Inertial is the one for
   * locomotion (no averaging of two cycles, no foot slide). */
  blend?: ClipBlendKind
  /** Start fading out this many ms before a `loop: false` clip ends, in
   * core, so a one-shot returns to what is under it without a timer
   * (Godot's OneShot fadeout, Unreal's montage blend-out); onFinish still
   * fires at the end. */
  fadeOutMs?: number
  /** The layer to play on (declared by `layer()`); the base when absent. */
  layer?: string
  /** A mask for this player alone, on top of its layer's. */
  mask?: ClipMaskSpec
  /** The subclip, seconds: the player's time stays within [start, end],
   * loops within it, finishes at `end` (Three's subclip, Godot's
   * play_section). */
  start?: number
  end?: number
  /** Where to start, seconds (clamped to the subclip). Default 0. */
  time?: number
  /** The initial weight, default 1. With `exclusive: false` a blend
   * space drives it afterwards through setWeight. */
  weight?: number
  /** Whether the other clips on the layer fade out (default true). false
   * adds the clip alongside them, for blend spaces and sync groups. */
  exclusive?: boolean
  /** On an additive layer: what the clip's deltas are taken against
   * (default "first"). Ignored on an override layer. */
  additiveReference?: ClipAdditiveReferenceSpec
}

export type ClipMixerOptions = {
  /** Layers above the base, in order, by name (`layer()` adds more). */
  layers?: Record<string, ClipLayerOptions>
}

export type ClipMarkerEvent = {
  clip: string
  name: string
  phase: "instant" | "begin" | "end"
  /** The marker's authored time, seconds. */
  time: number
  data?: unknown
  /** The player's effective weight (its own times its layer's) at the
   * crossing: threshold a footstep at 0.01 yourself. */
  weight: number
  layer: string
}

/** A clip mixer: the face `createMixer` returns in @solidrt/2d, and the
 * part of @solidrt/3d's that is not root motion or a curve route. `P` is
 * the face's play options (3d adds `inPlace`). */
export type ClipMixer<P extends ClipPlayOptions = ClipPlayOptions> = {
  /** (Re)start a clip by name; an unknown name throws listing what the
   * subject has. The subject must be live (a model in a scene, a skeleton
   * in a layer). */
  play(name: string, opts?: P): void
  /** Fade every active clip (on `layer`, or everywhere) out over fadeMs
   * (instantly without), to what is under its layer - rest for the
   * base. */
  stop(opts?: { fadeMs?: number; layer?: string }): void
  /** Names of the clips currently playing or fading in (on `layer`, or
   * everywhere). */
  playing(layer?: string): string[]
  /** Declare a layer above the existing ones (ordered by first
   * declaration), or change a declared one's mode and mask. */
  layer(name: string, opts?: ClipLayerOptions): void
  /** Ramp a layer's weight over fadeMs (default 0, a snap) of the
   * subject's time, in core: switch an aim on and off without per-frame
   * JS. The base layer's weight fades toward rest. */
  setLayerWeight(name: string, weight: number, opts?: { fadeMs?: number }): void
  /** Drop a layer and whatever plays on it. */
  removeLayer(name: string): void
  /** Make the named clips a sync group (Unreal's): whenever they play
   * together the heaviest leads and the others follow its phase, so a
   * walk-to-run blend does not foot-slide. `sync: "markers"` aligns the
   * markers common to every clip (left and right foot plants) instead of
   * normalized time. One group per clip. */
  group(name: string, clips: string[], opts?: { sync?: "time" | "markers" }): void
  /** Dissolve a group. */
  ungroup(name: string): void
  /** Write a playing clip's weight (ramped over fadeMs, default 0): the
   * blend-space channel. */
  setWeight(name: string, weight: number, opts?: { fadeMs?: number }): void
  /** Replace a clip's markers (the file's or set here). */
  markers(name: string, markers: ClipMarker[]): void
  /** Whether the playing clip is inside the named window now. */
  inside(name: string, marker: string): boolean
  /** A curve's value as of this frame's advance (the clips' float tracks,
   * blended like the pose), or undefined when nothing playing carries
   * it. */
  curve(name: string): number | undefined
  /** A playing clip's time, seconds (undefined when it is not playing). */
  time(name: string): number | undefined
  /** Scrub a playing clip to `time` (clamped to its subclip). Markers it
   * jumps over do not fire; a window it leaves ends, one it lands in
   * begins. Pair it with `inertialize` to hide the jump. */
  seek(name: string, time: number): void
  /** Change a playing clip's rate (Three's action.timeScale). */
  setSpeed(name: string, speed: number): void
  /** Start an inertial transition now over `ms`: whatever the pose does
   * next frame (a seek, a layer switched on, a group change) is
   * smoothed from where it is. play() with blend "inertial" does this
   * for you. */
  inertialize(ms: number): void
  /** Fired once when a `loop: false` clip reaches its end; the pose
   * holds until another play(). A plain field, like node pointer
   * handlers. */
  onFinish?: (name: string, layer: string) => void
  /** Fired on every wrap of a looping clip. */
  onLoop?: (name: string, layer: string) => void
  /** Fired per marker crossing, in time order, in the frame's JS after
   * the advance (like onFinish). */
  onMarker?: (event: ClipMarkerEvent) => void
  /** Stop everything, drop the rig and stop following the subject's
   * membership; a mixer that owns its clips (a 3d rig over nodes) also
   * frees the core clips it registered (a model's or a skeleton's are
   * freed by its own dispose or destroy). */
  dispose(): void
  /** The subject's clip names, in file order. */
  clips: string[]
  /** @internal The core rig while the subject is live. */
  _rig: RigId | null
}

/** What a mixer animates, as a face describes it to createClipMixer. */
export type ClipMixerSubject<P extends ClipPlayOptions = ClipPlayOptions> = {
  /** What the subject is called in messages ("model", "skeleton"). */
  noun: string
  /** Where a live subject is, for the message of a play while it is
   * not ("in a scene (add() it first)"). */
  liveHint: string
  /** Where a live joint is, for the warning when one is gone ("in the
   * scene"). */
  liveWhere: string
  /** The joint names, one per slot of the table the clips' channels
   * index (`ClipChannel.node`). */
  names: readonly string[]
  clips: Clip[]
  /** The node whose time scale the rig runs at, or null while the
   * subject is not live. */
  clock(): NodeId | null
  /** The joints' live node ids in table order, or null while one is not
   * live. The core poses them from the bind on. */
  live(): NodeId[] | null
  /** The table index of a joint handle (a mask entry that is not a name),
   * or -1 when the handle is not a joint of this subject. */
  jointOf(handle: object): number
  /** The table indices of the joints below joint `index`, at any depth. */
  below(index: number): number[]
  /** Follow the subject's membership: `enter` when it becomes live,
   * `leave` when it stops. Returns what stops following. */
  follow(hooks: { enter(): void; leave(): void }): () => void
  /** Whether dispose frees the clips' core ids (a 3d rig over nodes); a
   * model's or a skeleton's own teardown frees its clips. */
  ownsClips: boolean
  /** Throws for a clip the subject cannot play (a weights channel wider
   * than its node's register). */
  check?(clip: Clip): void
  /** The core clip a play uses before an additive form (3d's root
   * corrections); the clip as authored when absent. */
  playClip?(clip: Clip, opts: P, additive: boolean): number
  /** A player started for `clip` on layer `layer` of `mode`. */
  started?(clip: Clip, player: PlayerId, layer: string, mode: "override" | "additive"): void
  /** A marker crossing, before the mixer's onMarker sees it (2d's draw
   * order keys). */
  marked?(event: ClipMarkerEvent): void
  /** A player is gone. */
  ended?(player: PlayerId): void
  /** The rig was made (the subject entered). */
  bound?(rig: RigId): void
}

// The packed-clip codes of flux:spatial's createClip layout.
const PATH_CODE = { position: 0, rotation: 1, scale: 2, weights: 3, curve: 4 } as const
const INTERP_CODE = { step: 0, linear: 1, cubic: 2 } as const
// Meta words per channel in that layout.
const CLIP_META_WORDS = 5
// The base layer's name and index.
const BASE_LAYER = "base"
// The marker phases a setPlayer's changes name, by code.
const PHASES: ClipMarkerEvent["phase"][] = ["instant", "begin", "end"]

// Core events (emitted before each frame's JS) routed back to the owning
// mixer's action by player id.
const PLAYER_ENDS = new Map<number, (reason: string) => void>()
on("spatialClipEnd", (event: { player: number; reason: string }) => {
  PLAYER_ENDS.get(event.player)?.(event.reason)
})
const PLAYER_LOOPS = new Map<number, () => void>()
on("spatialClipLoop", (event: { player: number }) => {
  PLAYER_LOOPS.get(event.player)?.()
})
const PLAYER_MARKERS = new Map<number, (marker: number, phase: ClipMarkerEvent["phase"], weight: number) => void>()
on("spatialClipMarker", (event: { player: number; marker: number; phase: ClipMarkerEvent["phase"]; weight: number; layer: number }) => {
  PLAYER_MARKERS.get(event.player)?.(event.marker, event.phase, event.weight)
})
const RIG_ENDS = new Map<number, () => void>()
on("spatialRigEnd", (event: { rig: number }) => {
  RIG_ENDS.get(event.rig)?.()
})

/** Pack channels and curves into the core's createClip layout and
 * register them; the markers follow. Returns the core clip id. */
export function registerClip(clip: Clip, channels: ClipChannel[]): number {
  let curves = clip.curves ?? []
  let count = channels.length + curves.length
  let meta = new Uint32Array(count * CLIP_META_WORDS)
  let timeCount = 0
  let valueCount = 0
  channels.forEach((c, i) => {
    // Target slot = the channel's node index: the rig's joint table is
    // the subject's node table in order.
    let at = i * CLIP_META_WORDS
    meta[at] = c.node
    meta[at + 1] = PATH_CODE[c.path]
    meta[at + 2] = INTERP_CODE[c.interpolation]
    meta[at + 3] = c.times.length
    meta[at + 4] = channelElements(c)
    timeCount += c.times.length
    valueCount += c.values.length
  })
  curves.forEach((c, k) => {
    let at = (channels.length + k) * CLIP_META_WORDS
    meta[at] = k
    meta[at + 1] = PATH_CODE.curve
    meta[at + 2] = INTERP_CODE[c.interpolation ?? "linear"]
    meta[at + 3] = c.times.length
    meta[at + 4] = 1
    timeCount += c.times.length
    valueCount += c.values.length
  })
  let times = new Float32Array(timeCount)
  let values = new Float32Array(valueCount)
  let t = 0
  let v = 0
  for (let c of [...channels, ...curves]) {
    times.set(c.times, t)
    t += c.times.length
    values.set(c.values, v)
    v += c.values.length
  }
  let id = spatial.createClip(clip.duration, meta, times, values, curves.map((c) => c.name))
  applyMarkers(id, clip.markers ?? [])
  return id
}

/** Write a marker list to a core clip. */
function applyMarkers(id: number, markers: ClipMarker[]): void {
  let sorted = sortedMarkers(markers)
  spatial.setClipMarkers(
    id,
    Float32Array.from(sorted, (m) => m.time),
    Float32Array.from(sorted, (m) => m.duration ?? 0),
    sorted.map((m) => m.name),
  )
}

/** Markers in the core's order (ascending time, stable), so an event's
 * index names the same marker here. */
function sortedMarkers(markers: ClipMarker[]): ClipMarker[] {
  return markers.slice().sort((a, b) => a.time - b.time)
}

/** Register the clip's baked channels with the core once; the id is
 * cached on the clip (shared by every mixer) and freed with
 * `freeClips`. */
export function coreClip(clip: Clip): number {
  if (clip._core !== undefined) return clip._core
  clip._core = registerClip(clip, clip.channels)
  return clip._core
}

/** A derived core clip of `clip` under `key`, made once by `make` and
 * cached on the clip beside its core id. */
export function clipVariant(clip: Clip, key: string, make: () => number): number {
  let cached = clip._coreVariants?.get(key)
  if (cached !== undefined) return cached
  let id = make()
  ;(clip._coreVariants ??= new Map()).set(key, id)
  return id
}

/** Free the core clips registered for `clips` (their own and every
 * variant); a later play registers them again. */
export function freeClips(clips: Clip[]): void {
  for (let clip of clips) {
    if (clip._core !== undefined) spatial.destroyClip(clip._core)
    clip._core = undefined
    if (clip._coreVariants !== undefined) for (let id of clip._coreVariants.values()) spatial.destroyClip(id)
    clip._coreVariants = undefined
  }
}

// One playing clip: the JS bookkeeping over a core player.
type Action = {
  name: string
  clip: Clip
  layer: string
  player: PlayerId
  /** A per-play mask, freed with the player. */
  mask: MaskId | null
  fadingOut: boolean
  finished: boolean
}

type LayerState = {
  name: string
  mode: "override" | "additive"
  mask: ClipMaskSpec | null
  weight: number
  /** The core layer index while bound. */
  index: number
  coreMask: MaskId | null
}

type GroupState = {
  name: string
  clips: Set<string>
  sync: "time" | "markers"
  /** The core group while members play. */
  id: number | null
}

/**
 * A clip mixer over a subject a face describes. One mixer per subject;
 * playback is core-driven - nothing to call per frame.
 */
export function createClipMixer<P extends ClipPlayOptions = ClipPlayOptions>(subject: ClipMixerSubject<P>, mixerOpts: ClipMixerOptions = {}): ClipMixer<P> {
  let noun = subject.noun
  let clipNamed = (name: string, what: string): Clip => {
    let clip = subject.clips.find((c) => c.name === name)
    if (clip === undefined) {
      throw new Error(what + ": no clip '" + name + "' (the " + noun + " has: " + (subject.clips.map((c) => c.name).join(", ") || "none") + ")")
    }
    return clip
  }
  // On an additive layer the clip plays as deltas against its reference,
  // derived once in core and cached beside the clip's other variants.
  let additiveForm = (clip: Clip, base: number, reference: ClipAdditiveReferenceSpec): number => {
    let rig = mixer._rig
    if (reference === "first") return clipVariant(clip, "additive:first:" + base, () => spatial.deriveAdditiveClip(base, { kind: "first" }))
    if (reference === "rest") {
      if (rig === null) throw new Error("play: the " + noun + " must be " + subject.liveHint + " before a rest-referenced additive clip can be derived")
      return clipVariant(clip, "additive:rest:" + base, () => spatial.deriveAdditiveClip(base, { kind: "rest", rig }))
    }
    let refClip = clipNamed(reference.clip, "play (additiveReference)")
    let time = reference.time ?? 0
    return clipVariant(clip, "additive:clip:" + base + ":" + reference.clip + ":" + time, () => spatial.deriveAdditiveClip(base, { kind: "clip", clip: coreClip(refClip), time }))
  }

  // Layers, by name, in order; the base first.
  let layers: LayerState[] = [{ name: BASE_LAYER, mode: "override", mask: null, weight: 1, index: 0, coreMask: null }]
  let layerNamed = (name: string, what: string): LayerState => {
    let layer = layers.find((l) => l.name === name)
    if (layer === undefined) throw new Error(what + ": no layer '" + name + "' (declared: " + layers.map((l) => l.name).join(", ") + ")")
    return layer
  }
  let groups: GroupState[] = []
  let groupOf = (clip: string): GroupState | undefined => groups.find((g) => g.clips.has(clip))
  let actions: Action[] = []
  // The joints' live ids while the rig is bound.
  let liveIds: NodeId[] = []

  // Masks: names and subtrees resolved to the rig's joints once per
  // declaration, to per-joint shares the core keys on node ids.
  let jointNamed = (ref: object | string, what: string): number => {
    if (typeof ref === "string") {
      let at = subject.names.indexOf(ref)
      if (at < 0) throw new Error(what + ": no node '" + ref + "' in the " + noun)
      return at
    }
    let at = subject.jointOf(ref)
    if (at < 0) throw new Error(what + ": the node is not a joint of this mixer")
    return at
  }
  let collect = (entry: ClipMaskEntry, what: string, into: Set<number>): void => {
    let handle = typeof entry === "string" || subject.jointOf(entry) >= 0 || !("node" in entry)
    let ref = handle ? { node: entry as object | string, subtree: false } : (entry as { node: object | string; subtree?: boolean })
    let at = jointNamed(ref.node, what)
    into.add(at)
    if (ref.subtree) for (let below of subject.below(at)) into.add(below)
  }
  let resolveMask = (spec: ClipMaskSpec, what: string): { default: number; shares: Map<number, number> } => {
    let shares = new Map<number, number>()
    let include = new Set<number>()
    let exclude = new Set<number>()
    for (let e of spec.include ?? []) collect(e, what + " include", include)
    for (let e of spec.exclude ?? []) collect(e, what + " exclude", exclude)
    let def = spec.include === undefined ? 1 : 0
    for (let n of include) shares.set(n, 1)
    for (let n of exclude) shares.set(n, 0)
    for (let s of spec.soft ?? []) {
      if (!(s.share >= 0 && s.share <= 1)) throw new Error(what + " soft: a share must be within 0..1")
      shares.set(jointNamed(s.node, what + " soft"), s.share)
    }
    return { default: def, shares }
  }
  let bindMask = (spec: ClipMaskSpec, what: string): MaskId => {
    let { default: def, shares } = resolveMask(spec, what)
    let nodes: NodeId[] = []
    let values: number[] = []
    for (let [joint, share] of shares) {
      let id = liveIds[joint]
      if (id === undefined) throw new Error(what + ": a masked joint is not live")
      nodes.push(id)
      values.push(share)
    }
    return spatial.createMask(def, nodes, Float32Array.from(values))
  }

  // The rig: made when the subject becomes live (or at creation when it
  // is), dropped when it leaves; the layers and their masks are
  // re-declared with it, the players are not (a re-entered subject plays
  // again from play()).
  let mixer: ClipMixer<P>
  let bind = (): void => {
    let clock = subject.clock()
    if (clock === null) return
    let ids = subject.live()
    if (ids === null) {
      console.warn("createMixer: a joint is no longer " + subject.liveWhere + "; the " + noun + " does not animate")
      return
    }
    liveIds = ids
    let rig = spatial.createRig(clock, ids)
    mixer._rig = rig
    RIG_ENDS.set(rig, () => {
      // The clock or a joint died under the core: every player is gone.
      for (let action of actions.slice()) dropAction(action)
      unbind()
    })
    layers.forEach((layer, i) => {
      layer.coreMask = layer.mask === null ? null : bindMask(layer.mask, "layer '" + layer.name + "' mask")
      if (i === 0) {
        if (layer.weight !== 1) spatial.setLayer(rig, 0, { weight: layer.weight })
        if (layer.coreMask !== null) spatial.setLayer(rig, 0, { mask: layer.coreMask })
      } else {
        layer.index = spatial.createLayer(rig, { weight: layer.weight, mode: layer.mode, mask: layer.coreMask ?? undefined })
      }
    })
    subject.bound?.(rig)
  }
  let unbind = (): void => {
    let rig = mixer._rig
    if (rig === null) return
    RIG_ENDS.delete(rig)
    mixer._rig = null
    liveIds = []
    for (let action of actions.slice()) dropAction(action)
    for (let g of groups) g.id = null
    for (let layer of layers) layer.coreMask = null
  }
  let leave = (): void => {
    let rig = mixer._rig
    if (rig !== null) {
      // The subject stops being live: every player goes with the rig,
      // its open windows ending now.
      for (let action of actions.slice()) destroyNow(action)
      spatial.destroyRig(rig)
    }
    unbind()
  }
  let unfollow = subject.follow({ enter: bind, leave })

  /** Report a marker crossing of an action's clip to onMarker. */
  let markerEvent = (action: Action, index: number, phase: ClipMarkerEvent["phase"], weight: number): void => {
    let marker = sortedMarkers(action.clip.markers ?? [])[index]
    if (marker === undefined) return
    let event: ClipMarkerEvent = { clip: action.name, name: marker.name, phase, time: marker.time, weight, layer: action.layer }
    if (marker.data !== undefined) event.data = marker.data
    subject.marked?.(event)
    mixer.onMarker?.(event)
  }
  /** The window changes a setPlayer returned (`[marker, phase, ...]`),
   * reported at once. */
  let reportChanges = (action: Action, changes: number[]): void => {
    if (changes.length === 0) return
    let weight = spatial.readPlayer(action.player)[1]! * (layers.find((l) => l.name === action.layer)?.weight ?? 1)
    for (let k = 0; k + 1 < changes.length; k += 2) markerEvent(action, changes[k]!, PHASES[changes[k + 1]!] ?? "instant", weight)
  }
  /** Destroy an action's player at once; the windows it was inside end
   * now. */
  let destroyNow = (action: Action): void => {
    let [, weight] = spatial.readPlayer(action.player)
    let layerWeight = layers.find((l) => l.name === action.layer)?.weight ?? 1
    let ended = spatial.destroyPlayer(action.player)
    for (let m of ended) markerEvent(action, m, "end", weight! * layerWeight)
    dropAction(action)
  }
  let dropAction = (action: Action): void => {
    PLAYER_ENDS.delete(action.player)
    PLAYER_LOOPS.delete(action.player)
    PLAYER_MARKERS.delete(action.player)
    subject.ended?.(action.player)
    if (action.mask !== null && mixer._rig !== null) spatial.destroyMask(action.mask)
    action.mask = null
    let i = actions.indexOf(action)
    if (i >= 0) actions.splice(i, 1)
    syncGroup(groupOf(action.name))
  }
  // A group's core half follows the players of its clips that are live.
  let syncGroup = (group: GroupState | undefined): void => {
    if (group === undefined) return
    let rig = mixer._rig
    if (rig === null) return
    let members = actions.filter((a) => group.clips.has(a.name) && !a.fadingOut).map((a) => a.player)
    if (members.length === 0) {
      if (group.id !== null) spatial.destroyGroup(group.id)
      group.id = null
    } else if (group.id === null) {
      group.id = spatial.createGroup(rig, members, group.sync)
    } else {
      spatial.setGroup(group.id, members)
    }
  }
  let actionNamed = (name: string, what: string): Action => {
    let action = actions.find((a) => a.name === name && !a.fadingOut)
    if (action === undefined) throw new Error(what + ": clip '" + name + "' is not playing")
    return action
  }
  let requireRig = (what: string): RigId => {
    if (subject.clock() === null || mixer._rig === null) throw new Error(what + ": the " + noun + " must be " + subject.liveHint + " before clips can play")
    return mixer._rig
  }
  let fadeOthers = (layer: string, except: Action | null, fadeMs: number): void => {
    for (let action of actions.slice()) {
      if (action.layer !== layer || action === except) continue
      if (fadeMs > 0) {
        if (action.fadingOut) continue
        action.fadingOut = true
        spatial.setPlayer(action.player, { fade: -1000 / fadeMs })
        syncGroup(groupOf(action.name))
      } else destroyNow(action)
    }
  }
  let start = (clip: Clip, layer: LayerState, opts: P, weight: number, fade: number): Action => {
    let rig = requireRig("play")
    subject.check?.(clip)
    let additive = layer.mode === "additive"
    let base = subject.playClip?.(clip, opts, additive) ?? coreClip(clip)
    let core = additive ? additiveForm(clip, base, opts.additiveReference ?? "first") : base
    let mask = opts.mask === undefined ? null : bindMask(opts.mask, "play '" + clip.name + "' mask")
    let window: [number, number] | undefined = undefined
    if (opts.start !== undefined || opts.end !== undefined) {
      let start = opts.start ?? 0
      let end = opts.end ?? clip.duration
      if (!(start >= 0 && end > start && end <= clip.duration)) throw new Error("play: '" + clip.name + "' start/end must satisfy 0 <= start < end <= " + clip.duration)
      window = [start, end]
    }
    if (opts.fadeOutMs !== undefined && !(opts.fadeOutMs >= 0)) throw new Error("play: fadeOutMs must be >= 0")
    let player = spatial.createPlayer(rig, core, {
      layer: layer.index,
      speed: opts.speed,
      loop: opts.loop,
      weight,
      fade,
      mask: mask ?? undefined,
      window,
      fadeOut: opts.fadeOutMs === undefined ? undefined : opts.fadeOutMs / 1000,
      time: opts.time,
    })
    let action: Action = { name: clip.name, clip, layer: layer.name, player, mask, fadingOut: false, finished: false }
    PLAYER_ENDS.set(player, (reason) => {
      if (reason === "finished") {
        action.finished = true
        mixer.onFinish?.(action.name, action.layer)
      } else {
        // Faded out, or the subject left / was disposed.
        dropAction(action)
      }
    })
    PLAYER_LOOPS.set(player, () => mixer.onLoop?.(action.name, action.layer))
    PLAYER_MARKERS.set(player, (index, phase, weight) => markerEvent(action, index, phase, weight))
    actions.push(action)
    subject.started?.(clip, player, layer.name, layer.mode)
    syncGroup(groupOf(clip.name))
    return action
  }

  mixer = {
    _rig: null,
    clips: subject.clips.map((c) => c.name),
    play(name, opts = {} as P) {
      let clip = clipNamed(name, "play")
      let layer = layerNamed(opts.layer ?? BASE_LAYER, "play")
      let fadeMs = opts.fadeMs ?? 0
      let weight = opts.weight ?? 1
      if (!(weight >= 0 && weight <= 1)) throw new Error("play: weight must be within 0..1")
      let exclusive = opts.exclusive ?? true
      if ((opts.blend ?? "crossfade") === "inertial") {
        if (exclusive) fadeOthers(layer.name, null, 0)
        start(clip, layer, opts, weight, 0)
        if (fadeMs > 0) spatial.inertialize(requireRig("play"), fadeMs)
      } else if (fadeMs > 0) {
        if (exclusive) fadeOthers(layer.name, null, fadeMs)
        start(clip, layer, opts, 0, (weight * 1000) / fadeMs)
      } else {
        if (exclusive) fadeOthers(layer.name, null, 0)
        start(clip, layer, opts, weight, 0)
      }
    },
    stop(opts = {}) {
      let fadeMs = opts.fadeMs ?? 0
      let names = opts.layer === undefined ? layers.map((l) => l.name) : [layerNamed(opts.layer, "stop").name]
      for (let layer of names) fadeOthers(layer, null, fadeMs)
    },
    playing(layer) {
      return actions.filter((a) => !a.fadingOut && (layer === undefined || a.layer === layer)).map((a) => a.name)
    },
    layer(name, opts = {}) {
      let weight = opts.weight ?? 1
      if (!(weight >= 0 && weight <= 1)) throw new Error("layer: weight must be within 0..1")
      let existing = layers.find((l) => l.name === name)
      let mode = opts.mode ?? existing?.mode ?? "override"
      let mask = opts.mask === undefined ? (existing?.mask ?? null) : opts.mask
      if (existing !== undefined) {
        if (existing.name === BASE_LAYER && mode !== "override") throw new Error("layer: the base layer is an override layer")
        if (existing.mode !== mode) throw new Error("layer: '" + name + "' is " + existing.mode + "; remove it to change its mode")
        existing.mask = mask
        existing.weight = weight
        let rig = mixer._rig
        if (rig !== null) {
          let old = existing.coreMask
          existing.coreMask = mask === null ? null : bindMask(mask, "layer '" + name + "' mask")
          spatial.setLayer(rig, existing.index, { weight, mask: existing.coreMask })
          if (old !== null) spatial.destroyMask(old)
        }
        return
      }
      if (mode !== "override" && mode !== "additive") throw new Error("layer: mode must be override or additive")
      let layer: LayerState = { name, mode, mask, weight, index: layers.length, coreMask: null }
      layers.push(layer)
      let rig = mixer._rig
      if (rig !== null) {
        layer.coreMask = mask === null ? null : bindMask(mask, "layer '" + name + "' mask")
        layer.index = spatial.createLayer(rig, { weight, mode, mask: layer.coreMask ?? undefined })
      }
    },
    setLayerWeight(name, weight, opts = {}) {
      if (!(weight >= 0 && weight <= 1)) throw new Error("setLayerWeight: weight must be within 0..1")
      let layer = layerNamed(name, "setLayerWeight")
      layer.weight = weight
      let rig = mixer._rig
      if (rig !== null) spatial.setLayer(rig, layer.index, { weight, fadeMs: opts.fadeMs ?? 0 })
    },
    removeLayer(name) {
      if (name === BASE_LAYER) throw new Error("removeLayer: the base layer stays")
      let layer = layerNamed(name, "removeLayer")
      for (let action of actions.slice()) if (action.layer === name) dropAction(action)
      let rig = mixer._rig
      if (rig !== null) {
        spatial.destroyLayer(rig, layer.index)
        if (layer.coreMask !== null) spatial.destroyMask(layer.coreMask)
      }
      let at = layers.indexOf(layer)
      layers.splice(at, 1)
      for (let l of layers) if (l.index > layer.index) l.index -= 1
    },
    group(name, clips, opts = {}) {
      for (let c of clips) clipNamed(c, "group")
      let sync = opts.sync ?? "time"
      let existing = groups.find((g) => g.name === name)
      for (let g of groups) if (g !== existing) for (let c of clips) if (g.clips.has(c)) throw new Error("group: clip '" + c + "' is already in group '" + g.name + "'")
      if (existing !== undefined) {
        if (existing.id !== null) spatial.destroyGroup(existing.id)
        existing.id = null
        existing.clips = new Set(clips)
        existing.sync = sync
        syncGroup(existing)
        return
      }
      let group: GroupState = { name, clips: new Set(clips), sync, id: null }
      groups.push(group)
      syncGroup(group)
    },
    ungroup(name) {
      let at = groups.findIndex((g) => g.name === name)
      if (at < 0) throw new Error("ungroup: no group '" + name + "'")
      let group = groups[at]!
      if (group.id !== null) spatial.destroyGroup(group.id)
      groups.splice(at, 1)
    },
    setWeight(name, weight, opts = {}) {
      if (!(weight >= 0 && weight <= 1)) throw new Error("setWeight: weight must be within 0..1")
      let action = actionNamed(name, "setWeight")
      let fadeMs = opts.fadeMs ?? 0
      if (fadeMs > 0) {
        let current = spatial.readPlayer(action.player)[1]!
        spatial.setPlayer(action.player, { fade: ((weight - current) * 1000) / fadeMs })
      } else spatial.setPlayer(action.player, { weight, fade: 0 })
    },
    markers(name, markers) {
      let clip = clipNamed(name, "markers")
      for (let m of markers) {
        if (!(m.time >= 0 && Number.isFinite(m.time)) || (m.duration !== undefined && !(m.duration >= 0))) throw new Error("markers: '" + m.name + "' needs a finite time >= 0 and a duration >= 0")
      }
      clip.markers = markers.slice()
      if (clip._core !== undefined) applyMarkers(clip._core, clip.markers)
      if (clip._coreVariants !== undefined) for (let id of clip._coreVariants.values()) applyMarkers(id, clip.markers)
    },
    inside(name, marker) {
      let action = actionNamed(name, "inside")
      let sorted = sortedMarkers(action.clip.markers ?? [])
      let at = sorted.findIndex((m) => m.name === marker && (m.duration ?? 0) > 0)
      if (at < 0) throw new Error("inside: clip '" + name + "' has no window '" + marker + "'")
      return spatial.markerInside(action.player, at)
    },
    curve(name) {
      let rig = mixer._rig
      return rig === null ? undefined : spatial.readCurve(rig, name)
    },
    time(name) {
      let action = actions.find((a) => a.name === name && !a.fadingOut)
      return action === undefined ? undefined : spatial.readPlayer(action.player)[0]
    },
    seek(name, time) {
      let action = actionNamed(name, "seek")
      reportChanges(action, spatial.setPlayer(action.player, { time }))
    },
    setSpeed(name, speed) {
      spatial.setPlayer(actionNamed(name, "setSpeed").player, { speed })
    },
    inertialize(ms) {
      spatial.inertialize(requireRig("inertialize"), ms)
    },
    dispose() {
      leave()
      unfollow()
      if (subject.ownsClips) freeClips(subject.clips)
    },
  }
  for (let [name, opts] of Object.entries(mixerOpts.layers ?? {})) mixer.layer(name, opts)
  bind()
  return mixer
}
