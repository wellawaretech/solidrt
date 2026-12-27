import type { InputProps, LayoutProps } from "@solidrt/core"
import type { StyleProps, TransitionProps } from "./types"
import { splitTransition, transitionEndFor, withTransitionDefaults } from "./types"
import { colorFade } from "./motion"
import { INPUT_KEYS, addSet } from "./root-props"

// The style keys the root view paints with; the rest go to the two rects.
const VIEW_STYLE_KEYS = [
  "x",
  "y",
  "scale",
  "scaleX",
  "scaleY",
  "rotate",
  "rotateX",
  "rotateY",
  "perspective",
  "originX",
  "originY",
  "clipRadius",
  "opacity",
] as const satisfies readonly (keyof StyleProps)[]

export interface ViewProps extends InputProps, TransitionProps {
  children?: any
  ref?: (node: { id: number }) => void
  layout?: LayoutProps
  style?: StyleProps
}

export function View(props: ViewProps) {
  let hasBackground = () =>
    props.style?.backgroundColor != null || props.style?.borderRadius != null
  let hasBorder = () => (props.style?.borderWidth ?? 0) > 0

  let split = () => splitTransition(props.transition)

  // The declaration first: props apply in order, and a value in the same
  // update animates under it.
  let root = () => {
    let set = {
      transition: split().root,
      onTransitionEnd: transitionEndFor("root", props.onTransitionEnd),
      ...props.layout,
    }
    addSet(set, props.style, VIEW_STYLE_KEYS)
    return addSet(set, props, INPUT_KEYS)
  }

  return (
    <view ref={props.ref} {...root()}>
      {hasBackground() ? (
        <d-rect
          transition={withTransitionDefaults(split().background, colorFade())}
          onTransitionEnd={transitionEndFor("background", props.onTransitionEnd)}
          color={props.style?.backgroundColor ?? "transparent"}
          radius={props.style?.borderRadius}
        />
      ) : null}
      {props.children}
      {hasBorder() ? (
        <d-rect
          drawStyle="stroke"
          transition={withTransitionDefaults(split().border, colorFade())}
          onTransitionEnd={transitionEndFor("border", props.onTransitionEnd)}
          color={props.style?.borderColor ?? "transparent"}
          strokeWidth={props.style?.borderWidth}
          radius={props.style?.borderRadius}
        />
      ) : null}
    </view>
  )
}