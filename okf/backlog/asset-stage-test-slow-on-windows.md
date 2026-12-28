---
title: Find why the asset stage test file is slow on Windows
description: packages/cli/tests/asset-stage.test.ts takes twice as long on Windows as on Linux in CI, and took more than 120 s on the Windows PC on 2026-12-23; time each test there and find what is slow on Windows.
created: 2026-12-23
---

# Find why the asset stage test file is slow on Windows

## Symptom

On 2026-12-23, on the Windows PC, `bun run sol test
packages/cli/tests/asset-stage.test.ts` took more than 120 s, which was then
the bound of a file. Each test of the file passes when it runs alone. On
Linux the whole file takes about 30 s, and on the Windows runner in CI 63 s
(2026-12-28).

`sol test` has no bound on the time of a file any more, only on the time
without a result, so the file no longer fails for this. It is still slow, and
a user who builds assets on Windows can meet the same cost.

## Done looks like

- The time of each test of the file on Windows is known, beside its time
  on Linux.
- What makes the file two to four times slower on Windows is found and
  fixed where it lives (the stage, a tool's start, the test's own waits),
  or is shown to be the platform's own cost (a process start, a file
  system).

## First step

Run the file on the Windows PC with a time for each test (one `sol test`
run per test name, or the timings `sol test` reports), and compare each
with the same test on Linux. The slowest one names where to look.
