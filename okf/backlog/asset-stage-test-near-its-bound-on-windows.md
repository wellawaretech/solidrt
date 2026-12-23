---
title: Find why the asset stage test file runs near its bound on Windows
description: packages/cli/tests/asset-stage.test.ts did not finish inside sol test's 120 s file bound on the Windows PC on 2026-12-23, while each of its tests passes alone and the whole file takes about 30 s on Linux; time each test there and find what is slow on Windows.
created: 2026-12-23
---

# Find why the asset stage test file runs near its bound on Windows

## Symptom

On 2026-12-23, on the Windows PC, `bun run sol test
packages/cli/tests/asset-stage.test.ts` did not finish inside the 120 s
that `sol test` gives one file: the file was ended at its bound. Each test
of the file passes when it runs alone. On Linux the whole file takes about
30 s. A file that runs near its bound on one platform fails there as soon
as that machine is a little slower, and the failure names the bound, not
the slow test.

## Done looks like

- The time of each test of the file on Windows is known, beside its time
  on Linux.
- What makes the file four times slower or more on Windows is found and
  fixed where it lives (the stage, a tool's start, the test's own waits),
  or, when it is the platform's own cost (a process start, a file
  system), the file is split so each part stays well inside the bound.
- The file finishes inside its bound on the Windows PC with a margin.

## First step

Run the file on the Windows PC with a time for each test (one `sol test`
run per test name, or the timings `sol test` reports), and compare each
with the same test on Linux. The slowest one names where to look.
