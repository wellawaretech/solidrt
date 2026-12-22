---
title: A killed subprocess takes its own children with it
description: flux:subprocess kills only the process it started, so a tool or child that started processes of its own leaves them running after a timeout or a stop (the asset build stage's tools); add a process-group option (Node's detached, with killing the group), with ore doing the per-OS part (a process group on Unix, a job object on Windows).
created: 2026-12-22
---

# A killed subprocess takes its own children with it

From the review of the asset build stage (wave-asset-conversion,
maintainer decision of 2026-12-22): planned for
[wave-sprites-and-frame-time](wave-sprites-and-frame-time.md).

## Symptom

`flux:subprocess` kills the process it started and nothing below it. A
tool the asset build stage kills at its bound, or stops on a dev server
shutdown, leaves any process the tool started running. The stage no longer
hangs on such a grandchild (it stops waiting on the pipes after a kill),
but the grandchild is not reaped: it keeps running, holding files and CPU.

2026-12-22, after the dev-server-shutdown work on main: part of this
exists now, in the CLI and not as a subprocess option. flux:process has
`descendants(pid, startedAt)` (a tree by pid and start, a dead parent's
orphans found by its start on Windows) and `kill(pid, { startedAt,
signal })`, and `stopTree` in `packages/cli/src/server/stop.ts` stops a
child with its tree: frozen with SIGSTOP then killed on Unix, listed and
killed parents first on Windows. The dev server's stop reaps what is
left below it. Not covered: the stage's `supervise`
(`packages/cli/src/stage/process.ts`) and `stop()` kill only the tool
(`child.kill()`), at its bound and on a shutdown, so on Unix its
grandchildren go to init before the reap looks and stay. The first step
of this item is now that `supervise` stops a tool through `stopTree`
(moved to `packages/cli/src/lib/` for the stage and the server to share)
with the grandchild test; the ore process group or job object is then
hardening for what a walk misses (a process that left the tree before
the freeze), to decide on its merits.

## Prior art

Node: `spawn(..., { detached: true })` puts the child in a new process
group on Unix, and `process.kill(-pid)` signals the group; on Windows a
job object with KILL_ON_JOB_CLOSE is the common answer (used by many
process managers). Deno and Bun: see what they offer, and take the shared
shape.

## Work

- ore: the per-OS part (new process group or session on Unix; a job object
  on Windows), and killing the whole group.
- forge/flux: the option on `flux:subprocess` and the kill of the group;
  the stage's `supervise` uses it for every tool.
- Tests on Linux and a second desktop OS: a child that starts a long-lived
  grandchild is killed with its grandchild.

## Done looks like

A tool killed at its bound or stopped by the stage leaves no process
behind, on every desktop OS; the asset stage's grandchild test asserts the
grandchild is gone.
