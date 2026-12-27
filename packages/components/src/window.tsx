import { createEffect, displayScale, warmText, withTextDefaults } from "@solidrt/core"
import type { InputProps, LayoutProps, WindowShaderProps } from "@solidrt/core"
import type { StyleProps } from "./types"
import { colorFade } from "./motion"
import { theme } from "./theme"
import { roleStyle, typeScaleStyles } from "./typography"

export interface WindowProps extends InputProps {
  children?: any
  title?: string
  fullscreen?: boolean
  // The window's own finish, a core window shader declaration forwarded
  // as-is. Unset, the window takes the theme's finish (theme.finish);
  // null opts out of that too.
  shader?: WindowShaderProps | null
  layout?: LayoutProps
  style?: StyleProps
}

// The theme's finish: its declaration with uScale (the display scale, a
// per-client fact the theme cannot know; for effects counted in logical
// px) merged into the params, or nothing while the theme has no program.
function themeFinish(): WindowShaderProps | null {
  let f = theme.finish
  if (f.program == null) return null
  return {
    program: f.program,
    params: { ...f.params, uScale: displayScale() },
    textures: f.textures,
    previous: f.previous,
    vertexCount: f.vertexCount,
  }
}

// A window is the root surface: it can't be transformed or bordered, so only
// the paint-only backgroundColor from style applies here. Its finish is the
// theme's, or the app's own (`shader`). Its content sits under the theme's
// text defaults (the body role in the text color), so a raw <text> in it
// matches a Text; a <TextDefaults> inside overrides them per key, and `null`
// clears a key back to the engine default. The defaults stand around the
// window element, so the children stay child expressions of the window, which
// contains an error one of them throws.
export function Window(props: WindowProps) {
  // The theme's type scale warmed ahead of the first screen, and again
  // when the theme or the text policy changes it (a warmed style costs
  // nothing twice).
  createEffect(
    () => typeScaleStyles(),
    styles => warmText(styles),
  )
  return withTextDefaults(
    () => ({ ...roleStyle("body"), color: theme.color.text }),
    () => (
      <window
        {...props.layout}
        title={props.title}
        fullscreen={props.fullscreen}
        shader={props.shader === undefined ? themeFinish() : props.shader}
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
        {props.style?.backgroundColor != null ? (
          <d-rect transition={colorFade()} color={props.style.backgroundColor} />
        ) : null}
        {props.children}
      </window>
    ),
  )
}
