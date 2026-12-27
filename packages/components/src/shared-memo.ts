import { createMemo, createRoot } from "@solidrt/core"

/**
 * One memo for the whole app, over a value many components derive alike from
 * the theme or the environment: each reads one value where it would derive
 * it, and runs again only when that value changes. Call it at module level
 * only. The memo is then made while nothing runs, in a root of its own that
 * is never disposed, and it has a committed value from the start: any code
 * can read it, an effect's callback included, and a read while an action
 * holds a change gets the value on screen, as a read of the state itself
 * does. `compute` runs at once, so it reads only what is set up by then, and
 * reactive state only.
 */
export function sharedMemo<T>(compute: () => T): () => T {
  return createRoot(() => createMemo(compute))
}
