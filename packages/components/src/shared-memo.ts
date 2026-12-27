import { createMemo, runWithOwner } from "@solidrt/core"

/**
 * One memo for the whole app, over a value many components derive alike from
 * the theme or the environment: each reads one value where it would derive
 * it, and runs again only when that value changes. Made at the first read and
 * under no owner, so it does not end with the component that read it first.
 * `compute` must read reactive state only.
 */
export function sharedMemo<T>(compute: () => T): () => T {
  let read: (() => T) | undefined
  return () => (read ??= runWithOwner(null, () => createMemo(compute)))()
}
