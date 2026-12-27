import { warmText } from "@solidrt/core"
import type { MeasureTextOptions } from "@solidrt/core"
import { theme, type TextVariant } from "./theme"
import { policy } from "./policy"
import { sharedMemo } from "./shared-memo"

// The run keys the theme's type scale does not set, at the engine's own
// defaults. The text of a component names them, so an enclosing
// <TextDefaults> does not restyle it: the theme styles a component, and only
// Text takes the color of the defaults. An editable field measures its text
// with the same values it draws with.
export const PLAIN_RUN = { fontStyle: "normal", fontStretch: 100, letterSpacing: 0 } as const

function readThemeRole(variant: TextVariant) {
  let role = theme.text[variant]
  return {
    fontFamily: theme.text.fontFamily,
    fontSize: role.size,
    lineHeight: role.lineHeight,
    fontWeight: role.weight,
  }
}

let themeRoles: { [V in TextVariant]: () => ReturnType<typeof readThemeRole> } = {
  caption: sharedMemo(() => readThemeRole("caption")),
  label: sharedMemo(() => readThemeRole("label")),
  body: sharedMemo(() => readThemeRole("body")),
  title: sharedMemo(() => readThemeRole("title")),
  heading: sharedMemo(() => readThemeRole("heading")),
}

// The font props of a type-scale role as the theme has them, before
// policy.textScale. Shared by everything in that role; read-only.
export function themeRole(variant: TextVariant) {
  return themeRoles[variant]()
}

// The font props of a type-scale role alone, which the Window sets as the
// text defaults of its content.
export function roleStyle(variant: TextVariant) {
  let role = themeRole(variant)
  return { ...role, fontSize: role.fontSize * policy.textScale }
}

// Resolved font props for a type-scale role, with the text policies applied:
// spread onto a <text> or d-text. fontSize carries policy.textScale
// (lineHeight is relative to the size, so it scales implicitly). It is the
// full run style, PLAIN_RUN included, so an enclosing <TextDefaults> changes
// none of it. Reactive when called inside a tracked scope, like any
// theme/policy read. The weight is the role's own: the text engine blends
// coverage with DirectWrite's recipe, so light-on-dark text needs no
// compensation at any display scale.
export function typeStyle(variant: TextVariant) {
  return { ...roleStyle(variant), ...PLAIN_RUN }
}

// Every role of the type scale, plus the mono family at body size for code
// spans.
const TYPE_SCALE_VARIANTS: TextVariant[] = ["caption", "label", "body", "title", "heading"]

// The font styles the theme's type scale draws in, as warmText takes them.
// Reactive like typeStyle: a theme or policy change yields the new set.
export function typeScaleStyles(): MeasureTextOptions[] {
  let styles: MeasureTextOptions[] = []
  for (let variant of TYPE_SCALE_VARIANTS) {
    let style = typeStyle(variant)
    styles.push({ fontFamily: style.fontFamily, fontSize: style.fontSize, fontWeight: style.fontWeight })
  }
  let body = typeStyle("body")
  styles.push({ fontFamily: theme.text.monoFamily, fontSize: body.fontSize, fontWeight: body.fontWeight })
  return styles
}

// Warm the text engine for the theme's type scale (see warmText in
// @solidrt/core): the components' Window does this on mount and on every
// theme change; an app without one calls it at startup.
export function warmTypeScale(): void {
  warmText(typeScaleStyles())
}
