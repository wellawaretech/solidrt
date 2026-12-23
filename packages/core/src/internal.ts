// Not app API. The seams the runtime's platform facts write through (the
// "touchMetrics" and "displayDensity" events land in the same setters),
// exported for the test window (@solidrt/test's `touch` and `pointsPerMm`
// options), which has no platform to report them. An
// app overrides the touch tuning with `setTouch` from @solidrt/core; the
// density is a platform fact it reads, never sets. Also the checks the
// extensions (@solidrt/2d, @solidrt/3d) share with core, so a value is
// refused in the same words everywhere.

export { checkTimeScale } from "./time-scale"
export { setPlatformTouch } from "./touch"
export { setPointsPerMm } from "./window"
// The clip registry the mixer faces share: a face that derives a clip
// variant (3d's root corrections) registers it here, and an owner frees
// its clips' core ids with freeClips.
export { clipVariant, coreClip, freeClips, registerClip } from "./mixer"
// The size bound on a file read from outside, the one the tools apply
// (@solidrt/core/convert re-exports it too).
export { checkSourceSize } from "./file-size"
// The runtime loaders' whole-file read, bounded by that check.
export { readBoundedFile } from "./read-bounded"
