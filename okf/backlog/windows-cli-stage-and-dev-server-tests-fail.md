---
title: The CLI's asset-stage and dev-server tests fail on Windows
description: On the Windows PC, on main (c25f7bd6), bun run sol test fails only inside packages/cli/tests - asset-stage, asset-stage-processes, asset-flows, dev-cache, dev-rebuild and dev-reload-plan - and three of those files fail the same three tests each on every run alone; this is the Windows run of the stage the asset wave still owed, read but not diagnosed.
created: 2026-12-24
---

# The CLI's asset-stage and dev-server tests fail on Windows

Read on the Windows PC on 2026-12-24, on main (c25f7bd6), while checking
okf/done/platform-cfg-remainder-outside-ore.md there. It is the Windows
run of the stage that okf/plans/wave-asset-conversion.md records as owed.

## What fails

`bun run sol test`, the whole suite: 2239 passed and 24 failed, one file
not completed; every failure is in `packages/cli/tests`:

- `asset-stage.test.ts`, `asset-stage-processes.test.ts`,
  `asset-flows.test.ts`: most of each file.
- `dev-cache.test.ts`: 3 of 5.

Run alone, twice, each of these fails the same tests both times:

- `dev-reload-plan.test.ts`, 3 of 4: "a watched change after an idle
  reload's loop ended ...", "a save that lands while a reload waits for
  its turn ...", "a background batch while a reload waits for its turn
  ...".
- `dev-rebuild.test.ts`, 3 of 5: "a reload asked for while a save's
  rebuild holds ...", "a kept result whose rerun fails the same way ...",
  "a source the background failed while a reload's loop ran ...".
- `dev-cache.test.ts`, 3 of 5: "a fresh record another process wrote
  ...", "a failed source that is removed and saved again ...", "a
  conversion failed on a reported input that cannot be read ...".

`dev-server-run-shutdown.test.ts` passes alone and failed once in a full
run. The same lists came out with the change of that plan applied, so
they are main's.

Everything outside `packages/cli/tests` passes there (the flux tests and
the app tests of every package).

## Not known

Why. No failure message was read past its title: the lists were taken to
compare two checkouts, not to diagnose. The first step is one failing
test's message from each file.

## Done looks like

- Each failing test is diagnosed: a defect of the stage or the dev server
  on Windows (fixed), or a test that assumes a unix behaviour (the test
  fixed, or the contract stated per platform).
- `bun run sol test` passes on Windows.
