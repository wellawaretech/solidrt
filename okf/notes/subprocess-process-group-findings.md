---
title: Findings of the subprocess process group item
description: What the process-group work found on each OS: tokio buffers a child's stdin write on Windows, the job lists an exited console host for a moment, macOS answers EPERM for a group of zombies, std makes Apple pipes without an atomic close-on-exec, nested jobs work.
created: 2026-12-23
---

# Findings of the subprocess process group item

From [subprocess-process-group](../done/subprocess-process-group.md).

- macOS: `leftover` from a group that holds only a zombie could not be
  made observable end to end there: the leader's unreaped child goes to
  launchd at the leader's exit and is reaped before `end` runs. The
  EPERM rule of `signal()` stays: EPERM is what `killpg` answers there
  for a zombie-only group.
- Windows, third run: `adopt` works inside a plain and a kill-on-close
  host job, and the dev client's shutdown tests (dev-server-shutdown,
  dev-server-run-shutdown) pass with `SOLIDRT_REQUIRE_DEV_CLIENT=1`.

- On Windows tokio 1.54.1 writes a child's pipes through its `Blocking`
  wrapper, whose `poll_write` copies up to 2 MiB into a buffer and answers
  Ok at once: a write's error comes only at the next write or at a flush.
  `output()` and `Child::write_stdin` never flushed, so on Windows a stdin
  write error was lost (before this item too). Both flush now; with it the
  error is `BrokenPipe` (OS error 109) and a grouped child that exits
  without reading its stdin gives its exit 20 of 20 times, a plain one the
  write error 20 of 20 (second Windows run). On Unix the flush does
  nothing.
- macOS: `killpg` of a group that holds only zombies answers EPERM, and
  ore counts every answer but ESRCH as "the group was there", so a zombie
  counts as left on macOS as on Linux (first Mac run).
- Windows, second run: `adopt` works when the host sits in a plain job or
  a kill-on-close job (nested jobs; a job that refuses nesting was not
  tried); an in-group member outside the tree is gone when the host's job
  closes under `taskkill /T /F` and under the CLI's reap; Ctrl+C in a
  console during `sol assets` ends the stage with 130 and its tools within
  about a second (scripted with `GenerateConsoleCtrlEvent`).
- macOS, first run: the guard's `ps -ww -o args=` line is exactly what
  `isGuardArgs` expects, and `/bin/sh` there is bash 3.2 in sh mode.

- On Apple targets std makes a pipe with `pipe()` and then sets
  close-on-exec on each end (`std/src/sys/pipe/unix.rs`, rust 1.100.1:
  `pipe2` with `O_CLOEXEC` only on Android, Linux and the BSDs), and its
  `posix_spawn` sets no `POSIX_SPAWN_CLOEXEC_DEFAULT`; the only lock it
  takes is its private environment lock. A spawn on another thread in
  that moment inherits both ends of any pipe std is making, the child
  stdio pipes as much as the lifeline. For the lifeline that delays the
  guard's end of file after a host death until the inheriting process
  exits; it never makes a wrong kill. The public API holds no way to
  close the window (no atomic flag on macOS, no access to std's lock);
  the fix belongs in std. To check on the Mac.
- On Windows tokio 1.54.1 reads a child's stdio pipes on its blocking
  pool, and a child inherits every inheritable handle of its parent, so a
  surviving descendant of a plain child holds that child's pipes. After a
  plain `output()` timed out (or a plain `spawn()` was killed) such a read
  stays parked until the descendant exits: one blocking thread per such
  call. `Runtime::drop` waits for the blocking pool without a bound, so a
  host that ended by dropping its runtime waited for that descendant
  (the flux binaries, an isolate's thread, lattice's windowless host);
  they end it through `flux::end_runtime` now, bounded by
  `RUNTIME_END_WAIT`. The desktop and iOS GUI hosts end with
  `process::exit` and never waited; a grouped child is free of it, as
  its job ends every holder.
- On Windows bun (libuv) puts a child it starts without `detached` in a
  kill-on-close job of its own, so it ends at that tool's exit and a
  grouped tool's `leftover` stays false for it; only a child outside such
  a job shows as left. The stage test's fixture spawns its child
  `detached` there.
- An app run by the dev client may start a `detached` child meant to
  outlive it. On Unix that child leads a group of its own and outlives
  the client's group; on Windows it stays in the client's job (no
  breakaway is allowed), so it ends when the client exits or is stopped.
  Open for the maintainer (see the report of review round 1).
- flux:tty's line reader drains stdin on a thread of its own, so a flux
  child that echoes the lines it reads never fills its stdout before it
  read its stdin; the flux test of the `output()` stdin case prints a
  block larger than a pipe before it reads.
