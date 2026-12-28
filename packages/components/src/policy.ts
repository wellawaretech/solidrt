import { capabilities, env, createSignal, gamepads } from "@solidrt/core"
import type { Capabilities } from "@solidrt/core"
import { sharedMemo } from "./shared-memo"

// Policies: how components should behave. Derived from capabilities by a
// replaceable resolver, with per-policy application overrides on top.
// Components consume policy.* and never ask what platform they are on.
// Theme answers "how does it look"; policies answer "how does it behave".

export type InteractionPolicy = "touch" | "desktop" | "hybrid"
export type DensityPolicy = "comfortable" | "compact" | "dense"
export type MotionPolicy = "normal" | "reduced" | "none"
export type NavigationPolicy = "bottomTabs" | "rail" | "sidebar"
export type LayoutPolicy = "singlePane" | "twoPane"

export type Policies = {
  interaction: InteractionPolicy
  density: DensityPolicy
  motion: MotionPolicy
  // Whether focused controls draw a visible focus indicator. Derived from
  // keyboard presence; the runtime cannot yet tell keyboard focus from pointer
  // focus (no Tab traversal), so this is per-session, not per-focus-source.
  focusRing: boolean
  // Multiplier on type-scale font sizes (Dynamic Type). Follows the OS
  // preference (env.textScale); override via setPolicy to pin it.
  textScale: number
  // Application policies: recommendations derived from the window size class
  // (layout), and from the resulting pane count (navigation).
  // The application owns the final decision; accept them by consuming
  // policy.navigation / policy.layout, or override via setPolicy.
  navigation: NavigationPolicy
  layout: LayoutPolicy
}

export type PolicyResolver = (caps: Capabilities) => Policies

// On runtimes with device enumeration, capabilities reflect connected devices
// from startup, so interaction settles immediately (and adapts on hotplug).
// Elsewhere capabilities are inferred from seen input traffic: interaction
// starts "hybrid" and settles as evidence arrives (the first mouse move flips
// a mouse-only session to "desktop").
export function defaultPolicyResolver(caps: Capabilities): Policies {
  let interaction: InteractionPolicy =
    caps.touch && caps.precisePointer
      ? "hybrid"
      : caps.touch
        ? "touch"
        : caps.precisePointer
          ? "desktop"
          : "hybrid"
  let layout: LayoutPolicy = caps.windowSizeClass === "expanded" ? "twoPane" : "singlePane"
  return {
    interaction,
    density: interaction === "desktop" ? "compact" : "comfortable",
    motion: "normal",
    // Any focus-driving input warrants the ring: a keyboard, or a gamepad -
    // which includes TV remotes, which register as gamepads and would
    // otherwise navigate ringless on keyboard-free TVs.
    focusRing: caps.keyboardNav || gamepads().some((p) => p != null),
    textScale: env.textScale,
    // Navigation follows the pane count, not its own breakpoint: a side strip
    // spends width, which a single-pane window is short of, so only a
    // two-pane layout earns one. "rail" is never a default output; it is the
    // narrow side nav an app can pick for a content-dense two-pane layout.
    navigation: layout === "twoPane" ? "sidebar" : "bottomTabs",
    layout,
  }
}

// Boxed: a bare function as the initial signal value would be taken for the
// writable-memo compute form of createSignal.
let [resolverBox, setResolverBox] = createSignal({ resolve: defaultPolicyResolver as PolicyResolver })
let [overrides, setOverrides] = createSignal<Partial<Policies>>({})

// The default resolver's policies, one memo each: a reader runs again when its
// policy changes, not on every fact the resolver reads (a gamepad snapshot, a
// step of a window resize).
let derived = sharedMemo(() => defaultPolicyResolver(capabilities))
let derivedPolicy: { [K in keyof Policies]: () => Policies[K] } = {
  interaction: sharedMemo(() => derived().interaction),
  density: sharedMemo(() => derived().density),
  motion: sharedMemo(() => derived().motion),
  focusRing: sharedMemo(() => derived().focusRing),
  textScale: sharedMemo(() => derived().textScale),
  navigation: sharedMemo(() => derived().navigation),
  layout: sharedMemo(() => derived().layout),
}

// The override, else the resolver's answer. An app's own resolver runs on
// every read: it may read state that is not reactive, which a memo would hold
// on to.
function resolvePolicy<K extends keyof Policies>(name: K): Policies[K] {
  let override = overrides()[name] as Policies[K] | undefined
  if (override != null) return override
  let { resolve } = resolverBox()
  return resolve === defaultPolicyResolver ? derivedPolicy[name]() : resolve(capabilities)[name]
}

/** Current policies, as reactive reads. */
export let policy = {
  get interaction(): InteractionPolicy {
    return resolvePolicy("interaction")
  },
  get density(): DensityPolicy {
    return resolvePolicy("density")
  },
  get motion(): MotionPolicy {
    return resolvePolicy("motion")
  },
  get focusRing(): boolean {
    return resolvePolicy("focusRing")
  },
  get textScale(): number {
    return resolvePolicy("textScale")
  },
  get navigation(): NavigationPolicy {
    return resolvePolicy("navigation")
  },
  get layout(): LayoutPolicy {
    return resolvePolicy("layout")
  },
}

/** Replaces how system policies derive from capabilities. */
export function setPolicyResolver(resolve: PolicyResolver) {
  setResolverBox({ resolve })
}

/**
 * Forces individual policies, overriding the resolver:
 * setPolicy({ density: "dense" }). An explicit undefined hands a policy back
 * to the resolver: setPolicy({ density: undefined }).
 */
export function setPolicy(partial: Partial<Policies>) {
  setOverrides((prev) => ({ ...prev, ...partial }))
}

