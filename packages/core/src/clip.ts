// The clip vocabulary every package with a clip mixer shares (@solidrt/3d's
// models and rigs, @solidrt/2d's skeletons): baked channels over a table of
// nodes, markers and float curves, in the shape flux:spatial's createClip
// takes and the native evaluator samples. And the pure sampling of one
// channel, the same glTF contract the evaluator implements, for checks,
// custom drivers and bake-side resampling. Plain data and array math, no
// scene or engine, so it runs headless and in a bake.

/** One animated property of one node: baked key times and values. */
export type ClipChannel = {
  /** Index into the subject's node table (a model's nodes, a skeleton's
   * bones then its slots). */
  node: number
  /** The node's local TRS, or "weights": the node's weights register (a
   * model's morph target weights, a skeleton slot's tint and visibility). */
  path: "position" | "rotation" | "scale" | "weights"
  /** glTF's three: "step" holds each key, "linear" lerps (a rotation
   * slerps), "cubic" is CUBICSPLINE - a Hermite with per-key tangents. */
  interpolation: "step" | "linear" | "cubic"
  /** Key times in seconds, ascending. */
  times: Float32Array
  /** One element per key: 3 floats for position/scale, 4 (a quaternion)
   * for rotation, one per register float for weights (`channelElements`
   * reads it off the data). "cubic" stores THREE elements per key -
   * in-tangent, value, out-tangent, in that order. */
  values: Float32Array
}

/** A time marker on a clip (Unity's AnimationEvent, Unreal's notify,
 * Godot's marker), fired by the mixer as the player crosses `time`; with
 * a `duration` above 0 a window (Unreal's notify state) with a begin and
 * an end. `data` rides along to the event. A glTF carries them in the
 * animation's `extras.markers`. */
export type ClipMarker = {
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
export type ClipCurve = {
  name: string
  interpolation?: ClipChannel["interpolation"]
  times: Float32Array
  values: Float32Array
}

/** One named animation: baked channels over the subject's nodes - what
 * a mixer plays. */
export type Clip = {
  name: string
  /** Seconds: the largest key time over the channels. */
  duration: number
  channels: ClipChannel[]
  /** The clip's markers (none when absent). */
  markers?: ClipMarker[]
  /** The clip's float curves (none when absent). */
  curves?: ClipCurve[]
  /** @internal The core clip id once a mixer registered it; freed by
   * the owner's dispose. */
  _core?: number
  /** @internal Derived core clips (a root variant, an additive form) by
   * variant key, registered on first such play; freed with `_core`. */
  _coreVariants?: Map<string, number>
}

/**
 * Floats per key value of a channel: 3 for position and scale, 4 for a
 * rotation, and for a weights channel one per register float - read off
 * the data, since the key count and the cubic triple fix it.
 */
export function channelElements(channel: ClipChannel): number {
  if (channel.path === "rotation") return 4
  if (channel.path !== "weights") return 3
  let perKey = channel.interpolation === "cubic" ? 3 : 1
  return channel.times.length === 0 ? 0 : channel.values.length / (channel.times.length * perKey)
}

/**
 * Sample one channel at `time` (seconds, clamped to the key range) into
 * `out` - 3 floats for position/scale, 4 for rotation, one per register
 * float for weights (`channelElements`). Pure array math: step holds the
 * earlier key, linear lerps (rotation slerps the shortest path), cubic
 * evaluates the glTF CUBICSPLINE Hermite (rotation renormalized, per
 * spec).
 */
export function sampleChannel(channel: ClipChannel, time: number, out: number[]): void {
  let times = channel.times
  let values = channel.values
  let keys = times.length
  let elements = channelElements(channel)
  let stride = channel.interpolation === "cubic" ? elements * 3 : elements
  // The value element offset within a key: cubic keys are [in, value, out].
  let mid = channel.interpolation === "cubic" ? elements : 0
  if (keys === 0) return
  if (time <= times[0]! || keys === 1) {
    for (let e = 0; e < elements; e++) out[e] = values[mid + e]!
    return
  }
  if (time >= times[keys - 1]!) {
    let at = (keys - 1) * stride + mid
    for (let e = 0; e < elements; e++) out[e] = values[at + e]!
    return
  }
  // The key pair around `time`: binary search for the last key at or
  // before it.
  let lo = 0
  let hi = keys - 1
  while (hi - lo > 1) {
    let m = (lo + hi) >> 1
    if (times[m]! <= time) lo = m
    else hi = m
  }
  let t0 = times[lo]!
  let t1 = times[hi]!
  let span = t1 - t0
  let s = span > 0 ? (time - t0) / span : 0
  let a = lo * stride + mid
  let b = hi * stride + mid
  switch (channel.interpolation) {
    case "step":
      for (let e = 0; e < elements; e++) out[e] = values[a + e]!
      return
    case "linear":
      if (channel.path === "rotation") slerpInto(out, values, a, b, s)
      else for (let e = 0; e < elements; e++) out[e] = values[a + e]! + (values[b + e]! - values[a + e]!) * s
      return
    case "cubic": {
      // glTF's Hermite: p(s) = h00 v0 + h10 d b0 + h01 v1 + h11 d a1,
      // where b0 is key lo's OUT-tangent and a1 key hi's IN-tangent
      // (per-second, so they scale by the span d).
      let s2 = s * s
      let s3 = s2 * s
      let h00 = 2 * s3 - 3 * s2 + 1
      let h10 = s3 - 2 * s2 + s
      let h01 = -2 * s3 + 3 * s2
      let h11 = s3 - s2
      let outTan = lo * stride + elements * 2
      let inTan = hi * stride
      for (let e = 0; e < elements; e++) {
        out[e] = h00 * values[a + e]! + h10 * span * values[outTan + e]! + h01 * values[b + e]! + h11 * span * values[inTan + e]!
      }
      if (channel.path === "rotation") normalizeQuat(out)
      return
    }
  }
}

// Above this cosine between two keys the slerp's sin(theta) is noise and a
// straight lerp is within float precision of the arc (normalized after,
// like any other result).
const SLERP_LERP_COS = 0.9995

/** The shortest-arc slerp of the quaternions at `values[a]` and
 * `values[b]` by `s`, normalized, into `out[0..4]`. */
function slerpInto(out: number[], values: ArrayLike<number>, a: number, b: number, s: number): void {
  let ax = values[a]!, ay = values[a + 1]!, az = values[a + 2]!, aw = values[a + 3]!
  let bx = values[b]!, by = values[b + 1]!, bz = values[b + 2]!, bw = values[b + 3]!
  let cos = ax * bx + ay * by + az * bz + aw * bw
  if (cos < 0) {
    cos = -cos
    bx = -bx
    by = -by
    bz = -bz
    bw = -bw
  }
  let wa = 1 - s
  let wb = s
  if (cos < SLERP_LERP_COS) {
    let theta = Math.acos(cos > 1 ? 1 : cos)
    let sin = Math.sin(theta)
    wa = Math.sin((1 - s) * theta) / sin
    wb = Math.sin(s * theta) / sin
  }
  out[0] = wa * ax + wb * bx
  out[1] = wa * ay + wb * by
  out[2] = wa * az + wb * bz
  out[3] = wa * aw + wb * bw
  normalizeQuat(out)
}

/** Normalize the quaternion in `q[0..4]` in place (identity when zero). */
function normalizeQuat(q: number[]): void {
  let len = Math.hypot(q[0]!, q[1]!, q[2]!, q[3]!)
  if (len === 0) {
    q[0] = 0
    q[1] = 0
    q[2] = 0
    q[3] = 1
    return
  }
  q[0] = q[0]! / len
  q[1] = q[1]! / len
  q[2] = q[2]! / len
  q[3] = q[3]! / len
}
