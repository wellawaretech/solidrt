// Not app API. The seams the runtime's platform sources will write
// through (okf/backlog/physical-display-density.md), reached today only by
// the test window (@solidrt/test's `touch` and `pointsPerMm` options). An
// app overrides the touch tuning with `setTouch` from @solidrt/core; the
// density is a platform fact it reads, never sets. Also the checks the
// extensions (@solidrt/2d, @solidrt/3d) share with core, so a value is
// refused in the same words everywhere.

export { checkTimeScale } from "./time-scale"
export { setPlatformTouch } from "./touch"
export { setPointsPerMm } from "./window"
