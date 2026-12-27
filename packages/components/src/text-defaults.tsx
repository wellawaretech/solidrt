import { children, withTextDefaults } from "@solidrt/core"
import type { Element, TextDefaultsOptions } from "@solidrt/core"

export interface TextDefaultsProps extends TextDefaultsOptions {
  children?: any
}

/**
 * Sets the text style of the raw `<text>` and `<d-text>` elements written in
 * it, over core's `withTextDefaults`: per key a value sets the default,
 * `undefined` takes the enclosing one and `null` clears it. A `Text` takes
 * the color only, and the other components take nothing.
 *
 *   <TextDefaults color={theme.color.onPrimary}>
 *     <text>on the fill</text>
 *   </TextDefaults>
 */
export function TextDefaults(props: TextDefaultsProps): Element {
  return withTextDefaults(
    () => props,
    // children(), not a fragment: it also builds a function child inside the
    // scope, and leaves an error to the element that holds the tag. Solid's
    // Element type does not name the accessor it returns.
    () => children(() => props.children) as unknown as Element,
  )
}
