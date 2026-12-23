---
title: Check the flux type declarations against what the runtime exports
description: Nothing verifies packages/flux-types against the modules and globals flux registers (flux/CLAUDE.md says so itself), so a renamed export or a new one ships with declarations that are wrong or missing and the first to notice is an app's typecheck or a runtime "is not a function".
created: 2026-12-23
---

# Check the flux type declarations against what the runtime exports

From the flux review of 2026-12-10 in [okf/review/](../review/flux.md):
the testing paragraph and the second half of recommendation 10. Filed by
the triage of 2026-12-23. Related checks, each on another pair:
[release-example-parity-check](release-example-parity-check.md),
[core-docs-generated-props](core-docs-generated-props.md),
[release-readiness-checks](release-readiness-checks.md) ("types and
runtime in lockstep" names the need without the mechanism).

## Problem

`packages/flux-types` is written by hand beside about 27 `flux:*` modules
and the standards globals. `flux/CLAUDE.md` states that nothing verifies
parity automatically. The web standards wave needed a follow-up commit to
align the declarations (33f7d3b0).

## What it involves

- The runtime side is cheap to enumerate: a flux test imports every
  `flux:*` module and lists its export names, and lists the globals the
  standards layer defines.
- The declaration side: the names each `declare module "flux:..."` block
  and the global declarations export. The TypeScript compiler API gives
  them.
- The check compares names and the kind (function, class, value). Shapes
  beyond that stay with review: a signature check would need a runtime
  type model the engine does not have.
- Feature-gated modules (`gui`, `intl`, `test`) are compared under the
  build that has them.
- "Left out" lists in the `.d.ts` headers stay prose; the check covers
  what is declared and what exists.

## Done looks like

- `bun run sol test` fails when a module exports a name its declaration
  lacks, or a declaration names an export that does not exist. Proven by
  planting one of each.
- It runs in CI on the builds that have every feature.
- The line in `flux/CLAUDE.md` says what the check covers.
