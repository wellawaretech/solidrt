import { createMemo, textDefaults } from "@solidrt/core"
import type { InputProps } from "@solidrt/core"
import type { StyleProps, TextLayoutProps, TransitionProps, TransitionViewProp } from "./types"
import { splitTextLayout, splitTransition, transitionEndFor, withTransitionDefaults } from "./types"
import { theme, type TextVariant } from "./theme"
import { policy } from "./policy"
import { colorFade } from "./motion"
import { PLAIN_RUN } from "./typography"

// Semantic text colors, resolved through the theme. Curated: only tokens that
// make sense as a text fill; style.color takes raw values for anything else.
export type TextColor = "text" | "textMuted" | "primary" | "onPrimary" | "danger"

export interface TextProps extends InputProps, TransitionProps<TransitionViewProp | "color"> {
  children?: any
  // Typography role from the theme's type scale; defaults to "body". Explicit
  // layout font props override the role's fields individually. fontSize
  // (role-derived or explicit) is multiplied by policy.textScale; for text
  // that must not scale, use a core <text> that sets its own fontSize.
  variant?: TextVariant
  // Semantic color from the theme. Omitted (and not muted), the color of the
  // enclosing text defaults (a <TextDefaults>; the components Window sets
  // theme.color.text), else theme.color.text. style.color still wins.
  color?: TextColor
  // Sugar for color="textMuted".
  muted?: boolean
  ref?: (node: { id: number }) => void
  layout?: TextLayoutProps
  style?: StyleProps
}

export function Text(props: TextProps) {
  let role = () => theme.text[props.variant ?? "body"]
  let size = () => (props.layout?.fontSize ?? role().size) * policy.textScale
  let color = () => {
    if (props.style?.color != null) return props.style.color
    if (props.color != null || props.muted) return theme.color[props.color ?? "textMuted"]
    return textDefaults().color ?? theme.color.text
  }

  // Font keys live in layout (they affect measurement) but belong on the
  // inner <text> node, not the box <view>: only the box half is spread.
  let box = createMemo(() => splitTextLayout(props.layout, true).box)

  // The text node owns `color`; everything else a Text animates is on the
  // wrapper view. A shorthand or `all` reaches both.
  let split = () => {
    let t = splitTransition(props.transition)
    if (t.root == null || typeof t.root === "string") return { root: t.root, text: t.root }
    let { color, ...rest } = t.root as Record<string, unknown>
    let text: Record<string, unknown> = {}
    if (color !== undefined) text.color = color
    if (rest.all !== undefined) text.all = rest.all
    return {
      root: Object.keys(rest).length ? (rest as typeof t.root) : undefined,
      text: Object.keys(text).length ? (text as typeof t.root) : undefined,
    }
  }

  return (
    <view
      transition={split().root}
      onTransitionEnd={transitionEndFor("root", props.onTransitionEnd)}
      ref={props.ref}
      {...box()}
      x={props.style?.x}
      y={props.style?.y}
      scale={props.style?.scale}
      rotate={props.style?.rotate}
      opacity={props.style?.opacity}
      onPointerEnter={props.onPointerEnter}
      onPointerLeave={props.onPointerLeave}
      onPointerDown={props.onPointerDown}
      onPointerUp={props.onPointerUp}
      onPointerCancel={props.onPointerCancel}
      onPointerMove={props.onPointerMove}
      onWheel={props.onWheel}
      onFocus={props.onFocus}
      onBlur={props.onBlur}
      onKeyDown={props.onKeyDown}
      onKeyUp={props.onKeyUp}
      onTextInput={props.onTextInput}
      pointerEvents={props.pointerEvents}
    >
      <text
        transition={withTransitionDefaults(split().text, colorFade())}
        onTransitionEnd={transitionEndFor("root", props.onTransitionEnd)}
        color={color()}
        fontFamily={props.layout?.fontFamily ?? theme.text.fontFamily}
        fontSize={size()}
        lineHeight={props.layout?.lineHeight ?? role().lineHeight}
        fontStyle={props.layout?.fontStyle ?? PLAIN_RUN.fontStyle}
        fontStretch={PLAIN_RUN.fontStretch}
        letterSpacing={PLAIN_RUN.letterSpacing}
        fontWeight={props.layout?.fontWeight ?? role().weight}
        textAlign={props.layout?.textAlign}
        maxLines={props.layout?.maxLines}
      >
        {props.children}
      </text>
    </view>
  )
}