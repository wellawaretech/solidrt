---
title: Two test runs in one package wipe each other's files
description: The flux tests of a package share one data folder that is emptied before every engine, so two `sol test` runs in the same package and checkout at the same time fail with missing files; how to split a slow suite without that, and how to recognise it. Read before running tests side by side or in the background.
created: 2026-12-28
---

# Two test runs in one package wipe each other's files

`sol test` keeps its files in the project they belong to, not per run
(`packages/cli/src/test/main.ts`, `runFile`):

| Tests | Folder | Shared by |
|---|---|---|
| Flux tests | `<package>/.solidrt-data/test/data` | every flux test file of the package |
| App tests | `<package>/.solidrt-data/test/<file name>` | two runs of the same file |

The host empties the data folder before every engine, so for each test. Files
within one run go one after another and never notice. A second run in the same
package empties the folder under the first.

## How to prevent it

- One `sol test` per package and checkout at a time. A run that was started in
  the background counts, and so does one of a subagent.
- Look before you start one: `pgrep -af "[s]ol test"`. Wait for the run that
  is there, or stop it when it is yours.
- Split a slow suite by package, never by file within a package:
  `sol test packages/core`, `sol test packages/2d` and `sol test packages/cli`
  can run side by side.
- A second run of the same package goes in a worktree of its own
  ([parallel-worktrees](parallel-worktrees.md)).
- Tell a subagent which packages you are testing while it works, or run the
  tests only when it is done.

## How to recognise it

Failures in tests that the change does not touch, many at once, and other ones
each time: `No such file or directory` under `.solidrt-data/test/data`,
`command not found` for a program that is there, or a list of files that is
short by some. Run the file again alone before you look for a cause in the
code. On 2026-12-28 `asset-stage.test.ts` failed 22 of its 33 tests this way,
and none of them alone.
