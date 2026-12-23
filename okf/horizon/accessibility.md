---
title: Accessibility - a semantics tree and the platform bridges
description: The runtime has no semantics tree, no role, label, value or focus-order surface and no bridge to a platform accessibility API, so a screen reader sees one opaque window; the alloy review calls it the largest gap and a store-review and enterprise-audit blocker. A project the size of a subsystem across core, alloy and ore.
created: 2026-12-23
---

# Accessibility - a semantics tree and the platform bridges

From the alloy review of 2026-12-10 in [okf/review/](../review/alloy.md):
Missing 1 and recommendation 7. Filed as a direction by the triage of
2026-12-23: it is a subsystem, and whether and when is the maintainer's
call. The only item that touches the topic today is
[reduce-motion-preference](../backlog/reduce-motion-preference.md).

## What is missing

A screen reader (TalkBack, VoiceOver, Narrator, Orca), switch access and
voice control read an application through a tree of nodes with a role, a
name, a value, a state, bounds and actions. The runtime draws its own
pixels, so the OS sees a window with nothing in it. Nothing in `alloy/src`
names a semantics concept. The rendertree already carries a `label` per
node and a hit path, which is the start of the data, not of the surface.

## The case for

- A shipping app on iOS, Android, macOS or Windows meets an accessibility
  review: store guidelines, enterprise procurement, and law in several
  markets (the European Accessibility Act covers several categories of
  consumer apps since June 2025; which ones is to be read from the act
  before it is used as an argument).
- Every self-drawing UI runtime that ships apps has this layer: Flutter's
  semantics tree, Chrome's accessibility tree over its compositor,
  Compose's semantics.
- It is not only screen readers: UI automation and test tools read the
  same tree.

## The case against, and the cost

- It is large and per platform: AT-SPI on Linux, UI Automation on Windows,
  NSAccessibility on macOS, `AccessibilityNodeProvider` on Android,
  `UIAccessibility` on iOS. Each has its own threading and event rules.
- It reaches the component vocabulary: roles and names on every element
  kind, focus order, live regions, text ranges for an editor.
- A game-only audience does not need it; a UI-app audience does.

## Prior art

AccessKit (Rust; a platform-neutral tree with per-platform adapters, used
by egui and Bevy) is the candidate to measure against the dependency rule
before any design: its adapters, maintenance and platform coverage are to
be looked up then, not taken from this note. Flutter's
`SemanticsNode` and its per-platform bridges; Chrome's `AXTree`; ARIA for
the role and property names (the web is core's prior art, so the props
would be `role` and `aria-*`-shaped names, simplified).

## Rough shape

- core: role, name, value and state props on host elements, with defaults
  per element kind; focus order follows the tree.
- alloy: a semantics export beside layout (node, role, name, bounds,
  actions), updated by damage as the scene is.
- ore: the platform bridges, one facility, on the main thread.
- The same tree serves `/tree` and the test host.

## What would make it worth doing

A first app that has to pass a store or procurement review, or the API
freeze: roles on the element vocabulary are much cheaper before the freeze
than after it.
