import { untrack } from "@solidrt/core"
import { createTextBuffer } from "@solidrt/core/text-input"
import type { Element } from "@solidrt/core"
import { EditorField, type TextInputType } from "./editor-field"
import type { EditorKeyboardProps, EditorLayoutProps, StyleProps, TransitionProps } from "./types"
import { theme } from "./theme"

export type { TextInputType } from "./editor-field"

export interface TextInputProps extends TransitionProps, EditorKeyboardProps {
  /**
   * What the field is for. It picks the platform's keyboard, and turns
   * `autocorrect` off for `"email"`, `"username"`, `"password"` and `"pin"`.
   * `"password"` and `"pin"` also hide the text: the field draws one dot for
   * each character, and copy and cut do nothing. They are single-line only:
   * with `multiline` they throw. Default `"text"`.
   */
  type?: TextInputType
  /**
   * Shows the text of a `"password"` or `"pin"` field, for a button that
   * reveals it. Copy and cut work while it shows. The keyboard still treats
   * the field as a password, so it does not learn the word.
   */
  revealed?: boolean
  value?: string
  defaultValue?: string
  onInput?: (value: string) => void
  onSubmit?: (value: string) => void
  /**
   * The user backed out of the field: Escape, or the platform's back (the
   * Android button, a pad's back). Fires, then the field blurs, as `onSubmit`
   * does on Enter; `onBlur` follows either. Reports only: the value stays as
   * it is, reverting it is the app's call.
   */
  onCancel?: () => void
  onFocus?: () => void
  onBlur?: () => void

  placeholder?: string
  /** In UTF-16 code units, as `string.length`. Text past it is cut, between characters. */
  maxLength?: number
  disabled?: boolean
  autoFocus?: boolean
  /**
   * Multi-line editing: lines wrap at the field's width, Enter inserts a
   * newline (onSubmit never fires), Up/Down move by line. Unconstrained,
   * the field grows with its content (up to `maxRows` rows, then scrolls);
   * sized by its layout - a `height`, `flexGrow: 1` in a sized parent, a
   * parent too small for the content - it is a fixed box that scrolls to
   * the caret.
   */
  multiline?: boolean
  /** Multiline, unconstrained: rows to grow to before scrolling. Default unbounded. */
  maxRows?: number
  /**
   * Content at the end of the field, inside its border: a button that
   * reveals the password or clears the text, an icon. A press on it changes
   * no focus: a field keeps the focus and the keyboard it has, and this one
   * does not get them. A control of your own that stops the pointer down
   * (`stopPropagation`) calls `preventDefault` too, for the same. It stays
   * live on a `disabled` field. A string or a number is a unit: muted text,
   * and a press on it is a press on the field.
   */
  endContent?: Element

  ref?: (node: { id: number }) => void
  /**
   * The box, plus the font fields (`fontSize`, `fontFamily`, `lineHeight`,
   * `fontStyle`, `fontWeight`) the text is shaped in, as on Text: the theme
   * body font by default, `fontSize` scaled by `policy.textScale`. The rows,
   * caret and scrolling follow the font.
   */
  layout?: EditorLayoutProps
  style?: StyleProps
}

// A plain string field over the shared EditorField shell: the buffer is
// core's createTextBuffer and every line is one d-text of the line's text,
// anchored at its start: a boxed text would wrap again where a line is a hair
// wider alone than in its place in the word it was split from.
export function TextInput(props: TextInputProps) {
  return (
    <EditorField
      transition={props.transition}
      onTransitionEnd={props.onTransitionEnd}
      buffer={(step) =>
        createTextBuffer({
          value: () => props.value,
          // A one-shot initial value by contract (see createTextBuffer): read
          // once, deliberately untracked.
          defaultValue: untrack(() => props.defaultValue),
          onInput: (v) => props.onInput?.(v),
          maxLength: () => props.maxLength,
          step,
        })
      }
      renderLine={({ line, font, color }) => (
        <d-text anchorX="start" x={line().x} y={line().y} {...font()} color={color()} maxLines={1}>
          {line().text}
        </d-text>
      )}
      onSubmit={props.onSubmit}
      onCancel={props.onCancel}
      onFocus={props.onFocus}
      onBlur={props.onBlur}
      placeholder={props.placeholder}
      disabled={props.disabled}
      autoFocus={props.autoFocus}
      multiline={props.multiline}
      maxRows={props.maxRows}
      type={props.type}
      revealed={props.revealed}
      capitalize={props.capitalize}
      autocorrect={props.autocorrect}
      endContent={props.endContent}
      ref={props.ref}
      layout={props.layout}
      style={{ ...theme.components.textInput, ...props.style }}
    />
  )
}
