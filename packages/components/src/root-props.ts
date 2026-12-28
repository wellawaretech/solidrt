import type { InputProps } from "@solidrt/core"
import type { StyleProps } from "./types"

// What a component puts on its root view: its own props, what it paints with
// out of `style`, and the input props it forwards. A component takes some
// thirty of these and a caller sets a few, so they are gathered into one
// spread source that names only the ones that are set: a view with thirty
// attributes evaluates and compares all of them for every component mounted.
// A prop set later is in the next run, and one that goes away is cleared by
// the spread.

/** The style keys every component's root view paints with. */
export const ROOT_STYLE_KEYS = [
  "x",
  "y",
  "scale",
  "rotate",
  "opacity",
] as const satisfies readonly (keyof StyleProps)[]

/** The style keys a View's root view paints with: a View takes the whole transform and the clip. */
export const VIEW_STYLE_KEYS = [
  ...ROOT_STYLE_KEYS,
  "scaleX",
  "scaleY",
  "rotateX",
  "rotateY",
  "perspective",
  "originX",
  "originY",
  "clipRadius",
] as const satisfies readonly (keyof StyleProps)[]

/** The pointer half of the input props a component forwards. */
export const POINTER_KEYS = [
  "onPointerEnter",
  "onPointerLeave",
  "onPointerDown",
  "onPointerUp",
  "onPointerCancel",
  "onPointerMove",
  "onWheel",
  "pointerEvents",
] as const satisfies readonly (keyof InputProps)[]

/** The input props a component forwards. */
export const INPUT_KEYS = [
  ...POINTER_KEYS,
  "onFocus",
  "onBlur",
  "onKeyDown",
  "onKeyUp",
  "onTextInput",
] as const satisfies readonly (keyof InputProps)[]

/** Writes the `keys` that `from` sets onto `props`, and returns `props`. Reactive like any props read. */
export function addSet<T extends object, K extends string>(
  props: T,
  from: { readonly [P in K]?: unknown } | null | undefined,
  keys: readonly K[],
): T {
  if (from == null) return props
  for (let key of keys) {
    let value = from[key]
    if (value !== undefined) (props as Record<string, unknown>)[key] = value
  }
  return props
}
