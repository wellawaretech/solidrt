---
title: Nothing builds the website in CI
description: Done 2026-12-28 - CI builds the site, and the pre-commit hook runs make -C website check on a commit that stages a source of the site. The check names every error in the docs at once and writes nothing. CLAUDE.md says that the website is part of every change.
created: 2026-08-19
completed: 2026-12-28
---

# Nothing builds the website in CI

## What was built

- CI runs `make -C website build` in a job that has the flux binary (since
  2026-12-26).
- That runs on a push only. A new event prop broke the build on 2026-12-27, in
  local commits, and nothing said so. Thus `.githooks/pre-commit` runs
  `make -C website check` when a commit stages a source of the site. Without the
  flux binary or the installed packages, it says that it skipped the check.
- `make check` builds the site and writes nothing. It names every error in the
  docs: before, a build stopped at the first one.
- A build that fails leaves the last good `dist/site`. Before, the Makefile
  emptied it first.
- The check takes 2.4 seconds. The build took 6.7, most of it in the splitter of
  the declarations: for each type it blanked the comments of the rest of the
  file. It does so once per file now, for the build too.
- A check cannot see that a guide is out of date. CLAUDE.md, "Documentation",
  makes the pages of the site a part of each change.

Rejected: a check in `scripts/audit.ts` (it runs only when someone starts it),
and a rule alone (the same).

## The item as it was

`make -C website build` is the only thing that exercises the site generator,
its pull directives, and the headless-import path of everything the build
script touches (`packages/components/src/theme.ts` via `website/src/tokens.ts`,
the docs/ trees, the declaration splitter). None of it runs in CI, so a break
surfaces on the next manual rebuild, not on the change that caused it.

Evidence: the colord removal made theme.ts call `flux:rendertree` at module
init, which no plain flux binary resolves. The site build was broken from that
commit until the next local `make build` (2026-08-19), which happened to be
unrelated work.

Done looks like: a CI job that catches this class on the PR that introduces
it. Two tiers, cheapest first:

1. Bundle + import smoke, no runtime binary needed: run the `sol bundle`
   step (parse/resolve errors) and `bun -e 'import("./website/src/tokens.ts")'`
   (headless-import regressions of the components theme). Cheap enough for the
   existing js job.
2. Full `make -C website build`, which needs the host flux binary - only
   worth it as part of a job that already builds the runtime, and only useful
   as a gate. Flux exits non-zero on an uncaught error since
   [flux-bin-exit-code](../done/flux-bin-exit-code.md), so the directive and
   coverage guards (which throw) now fail the build when run.

Involves: one CI job/step, no product code. The components docs coverage gate
(`scripts/build-components-docs.ts --check`) already runs in CI and is
separate from this.
