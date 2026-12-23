---
title: Three dev-rebuild tests fail on Windows, waiting for a change the server never reports
description: On the Windows PC three tests of packages/cli/tests/dev-rebuild.test.ts fail with "No a change detected within ~19 s", already on the wave's start commit; find whether the dev server's watcher misses the test's save there or the test's wait is too short on that machine.
created: 2026-12-23
---

# Three dev-rebuild tests fail on Windows, waiting for a change the server never reports

## Symptom

On the Windows PC, three tests of `packages/cli/tests/dev-rebuild.test.ts`
fail with `No a change detected within ~19 s`, followed by the server's
output. The same three fail on 93efc13b, the start commit of the wave
sprites-and-frame-time, built and run there by the Windows run of
subprocess-process-group. So the failure is older than that wave's
changes. On Linux every test of the file passes.

## What the message says

The text comes from `save()` in `packages/cli/tests/dev-harness.ts`.
`save()` writes a file of the test's project, then waits (`until`) for
one more `[cli] Change detected` line (`CHANGED`) from the dev server.
The wait ends when the time left to the test (`msLeft()`) is used up,
which was about 19 s there. So the dev server printed no change line for
that save within the test's time.

Not yet recorded: which three tests fail, and whether they all fail at
their first `save()` or at a later one.

## First step

Find out on the Windows PC which of these two it is:

- The watcher misses the change: the server never prints the change line,
  however long it runs (for example, a write that replaces the file in a
  way the Windows watch does not report, or a watch armed after the
  write).
- The wait is too short there: the line comes, but after the test's time
  is up (a slow first bundle or a slow watch start on that machine).

Run one failing test alone with a long test time and keep the server's
output; it shows which one it is. Then fix the cause: the watch, or the
test's bound.

## Done looks like

All tests of `dev-rebuild.test.ts` pass on the Windows PC, and the cause
is written here before the item moves to `okf/done/`.
