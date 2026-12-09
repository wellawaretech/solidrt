// Not app API. The seams the runtime's platform sources will write
// through (okf/backlog/physical-display-density.md), reached today only by
// the test window (@solidrt/test's `touch` and `pointsPerMm` options). An
// app overrides the touch tuning with `setTouch` from @solidrt/core; the
// density is a platform fact it reads, never sets.

export { setPlatformTouch } from "./touch"
export { setPointsPerMm } from "./window"
