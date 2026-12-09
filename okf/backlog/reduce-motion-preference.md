---
title: OS reduce-motion preference is ignored
description: The components' built-in motion is gated on policy.motion, but nothing reads the OS "reduce motion" accessibility setting, so users who asked their system for less motion still get springs and slides unless the app calls setPolicy by hand.
tags: [components, policy, accessibility, alloy]
created: 2026-09-02
---

# OS reduce-motion preference is ignored

## Symptom

A user with the OS reduce-motion accessibility setting enabled still sees
the components' full motion (press springs, knob/indicator travel, popup
fades). `policy.motion` exists and the components honor it, but its
resolver always answers "normal": no platform fact feeds it.

## What done looks like

`defaultPolicyResolver` answers `motion: "reduced"` when the OS preference
is set, live on change like `systemTheme`. Apps keep the override path
(`setPolicy({ motion })`) for their own toggles.

## What it involves

- ore reports the fact (an OS facility, so ore by the placement rule, in
  its window part beside `theme.rs`; alloy only forwards the event). SDL
  has no API for it, so per platform:
  GTK/portal setting on Linux,
  `NSWorkspace.accessibilityDisplayShouldReduceMotion` on macOS,
  `SPI_GETCLIENTAREAANIMATION` on Windows,
  `Settings.Global ANIMATOR_DURATION_SCALE` on Android,
  `UIAccessibility.isReduceMotionEnabled` on iOS.
- Core exposes it next to `systemTheme` in environment.ts, shape below.
- The components' policy resolver consumes it; the component layer already
  degrades under "reduced" (fades kept, travel/scale snapped - see
  motion.tsx), so no component work remains.

## Shape (decided by [[runtime-policy-registry]])

Reduced motion is a fact, not a runtime policy: the runtime reports it
and applies it to nothing by itself. Native `transition` props and
`onFrame` motion run as the app wrote them (no hidden policy like
Android's system-wide animator scale); the components consume the fact
through their resolver, and an app without the components reads it
itself.

```ts
env.reducedMotion: "reduce" | "no-preference" | "unknown"
```

- The words are CSS's `prefers-reduced-motion` values, plus `"unknown"`
  until a runtime reports the fact (the `systemTheme` precedent). A
  sticky `reducedMotion` event, read lazily under no owner like the
  other env facts.
- Android reports `"reduce"` when `ANIMATOR_DURATION_SCALE` is 0 (the
  "Remove animations" setting), `"no-preference"` otherwise.
- `defaultPolicyResolver` answers `motion: "reduced"` on `"reduce"` and
  `"normal"` otherwise; the app's override stays `setPolicy({ motion })`.
