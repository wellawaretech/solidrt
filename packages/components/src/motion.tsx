import { withAlpha } from "@solidrt/core"
import type { Transition } from "@solidrt/core"
import { theme } from "./theme"
import { policy } from "./policy"
import { sharedMemo } from "./shared-memo"

// The components' built-in motion. Every default transition in the package
// is declared through these helpers, so timing comes from theme.motion and
// the whole set degrades together under policy.motion: "reduced" keeps the
// fades (color and opacity carry state; a fade is not movement) but snaps
// everything that travels or scales, "none" snaps it all. Each helper
// returns undefined while its motion is off. A caller's `transition` prop
// overrides a default per property (see withTransitionDefaults in types.ts)
// and `transition={null}` suppresses the defaults outright.

// Scale a pressed control shrinks to; the release springs back.
const PRESS_SCALE = 0.97
// Overshoot of the travel springs (switch knob, segmented indicator): a
// touch of bounce reads as physical without wobble.
const TRAVEL_BOUNCE = 0.15
// Fraction of its size a state mark (checkmark, radio dot) grows in from.
const MARK_FROM_SCALE = 0.4

let themeColorFade = sharedMemo(() => ({
  color: { duration: theme.motion.base, curve: "ease-out" } satisfies Transition,
}))
let themeScaleFeedback = sharedMemo(() => ({
  scale: { duration: theme.motion.fast } satisfies Transition,
}))
let themeElevation = sharedMemo(() => ({
  shadow: { duration: theme.motion.slow, bounce: TRAVEL_BOUNCE } satisfies Transition,
}))
let themeFaceMotion = sharedMemo(() => ({ ...themeColorFade(), ...themeElevation() }))

/** Press/hover feedback fade (the overlay tints): faster than colorFade so a press reads as immediate. */
export function feedbackFade(): Transition | undefined {
  if (policy.motion === "none") return undefined
  return { duration: theme.motion.fast, curve: "ease-out" } satisfies Transition
}

/** Travel spring for a control's moving part. Movement, so "reduced" snaps it too. */
export function travelMotion(bounce: number = TRAVEL_BOUNCE): Transition | undefined {
  if (policy.motion !== "normal") return undefined
  return { duration: theme.motion.slow, bounce } satisfies Transition
}

/**
 * Default `{ color: fade }` declaration for a themed paint node: its state
 * changes and the theme cross-fade. One object until the theme changes it, so
 * a node that takes it as it is, directly or through withTransitionDefaults
 * under a caller that declares nothing for that node, does not write its
 * transition again when its other props change. Shared; read-only.
 */
export function colorFade(): { color: Transition } | undefined {
  return policy.motion === "none" ? undefined : themeColorFade()
}

/** Default `{ scale: spring }` declaration for a control that shrinks on press. One object, as colorFade's. Shared; read-only. */
export function scaleFeedback(): { scale: Transition } | undefined {
  return policy.motion === "normal" ? themeScaleFeedback() : undefined
}

/** The scale a pressed control renders at: PRESS_SCALE under full motion, 1 otherwise (a scale snap is worse than none; the overlay tint still marks the press). */
export function pressScale(pressed: boolean): number {
  return pressed && policy.motion === "normal" ? PRESS_SCALE : 1
}

/**
 * Elevation motion for a face's shadows: a press sinking (its key shadow
 * fading to the contact shadow), a hover lift (the shadow growing out to
 * the next level), a retargeted level. A travel spring on the shadow
 * property, so "reduced" snaps it as it snaps the other movement. One
 * object, as colorFade's. Shared; read-only.
 */
export function elevationMotion(): { shadow: Transition } | undefined {
  return policy.motion === "normal" ? themeElevation() : undefined
}

/** Default declaration for a face's fill, which casts its shadows: colorFade and elevationMotion in one object. Shared; read-only. */
export function faceMotion(): { color: Transition; shadow?: Transition } | undefined {
  return policy.motion === "normal" ? themeFaceMotion() : colorFade()
}

/**
 * Enter/exit fade for an overlay surface mounted in place (modal, bottom
 * sheet): fades in at mount, fades out on removal. The node must set
 * `opacity` explicitly - only carried properties animate.
 */
export function popupFade(): { opacity: Transition } | undefined {
  if (policy.motion === "none") return undefined
  return { opacity: { duration: theme.motion.base, curve: "ease-out", from: 0, exit: 0 } satisfies Transition }
}

/**
 * Exit-only fade for popups that park offscreen until measured (tooltip,
 * menus): they fade in by writing opacity 0 -> 1 once positioned - a
 * mount-time `from` would play unseen - and fade out on removal.
 */
export function popupFadeOut(): { opacity: Transition } | undefined {
  if (policy.motion === "none") return undefined
  return { opacity: { duration: theme.motion.base, curve: "ease-out", exit: 0 } satisfies Transition }
}

/**
 * Enter/exit pop for a control's state mark (checkbox check, radio dot),
 * declared on a wrapper view that sets `opacity={1} scale={1}`: it fades
 * in/out, with a small scale pop under full motion only.
 */
export function markMotion(): { opacity: Transition; scale?: Transition } | undefined {
  if (policy.motion === "none") return undefined
  let declaration: { opacity: Transition; scale?: Transition } = {
    opacity: { duration: theme.motion.base, curve: "ease-out", from: 0, exit: 0 } satisfies Transition,
  }
  if (policy.motion === "normal")
    declaration.scale = {
      duration: theme.motion.slow,
      bounce: TRAVEL_BOUNCE,
      from: MARK_FROM_SCALE,
      exit: MARK_FROM_SCALE,
    } satisfies Transition
  return declaration
}

/**
 * The hover/pressed tint every pressable face draws over its own fill (the
 * tint layer of Surface, exported for a control that draws its own rows).
 * One always-mounted rect whose hidden state is the same tint at alpha 0,
 * not "transparent": a fade from transparent black would darken a dark
 * scheme's white tint midway. Pressed swaps in the deeper tint; showing,
 * hiding and the pressed/hover swap all fade at feedback speed.
 */
export function PressFeedback(props: {
  pressed?: boolean
  hovered?: boolean
  radius?: number | [number, number, number, number]
}) {
  let tint = () => (props.pressed ? theme.color.overlayPressed : theme.color.overlayHover)
  let fade = () => {
    let f = feedbackFade()
    return f === undefined ? undefined : { color: f }
  }
  return (
    <d-rect
      transition={fade()}
      color={props.pressed || props.hovered ? tint() : withAlpha(tint(), 0)}
      radius={props.radius}
    />
  )
}
