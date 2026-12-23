---
title: A killed subprocess takes its own children with it
description: flux:subprocess gets a `group` option (a process group with a lifeline guard on Unix, a job object on Windows, both in a new ore::child) whose kill, timeout, drop and exit end every process the child started; the stage and the dev server start their children with it and stop them through one shared stopTree, and the OS code of forge's subprocess and process modules moves to ore.
created: 2026-12-22
---

# A killed subprocess takes its own children with it

From the review of the asset build stage (wave-asset-conversion,
maintainer decision of 2026-12-22): planned for
[wave-sprites-and-frame-time](wave-sprites-and-frame-time.md).

## Symptom

`flux:subprocess` kills the process it started and nothing below it. A
tool the asset build stage kills at its bound, or stops on a shutdown,
leaves every process the tool started: they keep running, holding files
and CPU. The stage does not hang on them (it stops reading the pipes after
a kill), and its test ends such a child itself
(`packages/cli/tests/asset-stage.test.ts:336-338`, "an open question of
the plan").

The same fault next to it, found while reading:

- `timeoutMs` of `output()` and the drop of a child at an engine teardown
  kill one process (`forge/src/subprocess.rs:107`, `:164`, kill on drop).
- `output()` waits for the pipes to end, so a child that exits and leaves
  a process holding its stdout never returns without `timeoutMs`
  (`forge/src/subprocess.rs:128-133`, `wait_with_output`).
- Two bun-side kills end one process: the test runner at a file's timeout
  (`packages/cli/src/test/main.ts:316`) and a bun flow's last resort for
  a stage that did not stop (`packages/cli/src/lib/assets.ts:44`).

## What exists (checked in the code, commit 4cda47e1; the forge inventory and CI again at b8d6fb2a)

- `forge::subprocess`: `CommandSpec` (`forge/src/subprocess.rs:38-48`)
  with `detached`, which today means "outlives the spawner": null stdio,
  no kill on drop, its own process group on Unix and
  `CREATE_NEW_PROCESS_GROUP` on Windows (`:153-162`, `:194-195`). `kill()`
  notifies the `Supervisor`, which calls tokio's `start_kill` on the one
  child (`:253-255`, `:283-289`). `run_output` kills by dropping the
  future (`:127-133`).
- OS code in forge next to this item: `forge/src/subprocess.rs:159-162`,
  `:194`, `:312-339` (process group, creation flag, exit signal names);
  `forge/src/process.rs:258-283` (glibc `mallopt`), `:291-294` and
  `forge/src/process/crash.rs:124-199` (the Windows crash filter).
  okf/review/forge.md:299-305 names the same sites. One more site came
  with the `intl` merge (b8d6fb2a): `forge/src/intl/zone.rs:56-66`, a
  `cfg(windows)` choice of how many instants the default zone is checked
  at, because `ore::timezone::local_offset_at` ignores its date on
  Windows (`ore/src/timezone.rs:42-52`). Further OS code in
  forge that this item does not touch: `forge/src/net.rs:623`,
  `forge/src/path.rs:59`, `forge/src/video/transport.rs:129-140`,
  `forge/src/p2p/endpoint.rs:1526` and the `video` Android switches.
  `scripts/audit.ts:110` matches `target_os` only, so `cfg(unix)` and
  `cfg(windows)` pass it.
- `forge::process`: `descendants(pid, started)` and `kill(pid, started,
  signal)` over sysinfo's process table (`forge/src/process.rs:109-125`,
  `:168-235`); no `cfg` in them. `ore::signal::send` is the per-OS kill
  (`ore/src/signal.rs:85-95`, `:273-280`, `:303-315`).
- `flux:subprocess` marshals only (`flux/src/forge_plugins/subprocess.rs`);
  it has no per-engine JS source. Types:
  `packages/flux-types/modules/subprocess.d.ts`. `"subprocess"` is a base
  capability on every target (`flux/src/plugins/mod.rs:297`), Android and
  iOS included; nothing gates it per OS.
- The CLI has two tree stops. `stopTree` in
  `packages/cli/src/server/stop.ts:71-112` (flux side): Unix freezes the
  tree with SIGSTOP in a loop, kills the child, then SIGKILLs what it
  froze; Windows lists, kills parents first and polls for orphans by the
  dead parent's pid. `reap` (`:130-144`) kills what is left below the
  server at its end. `killTree` in `packages/cli/src/lib/kill-tree.ts`
  (bun side, the launcher's last resort, `packages/cli/src/main.ts:148`):
  `taskkill /T /F`, or one `ps` walk and SIGKILL each.
- The stage: `supervise` kills with `child.kill()`
  (`packages/cli/src/stage/process.ts:67-72`); `stop()` calls it for every
  running tool (`packages/cli/src/stage/stage.ts:906-910`). Its two
  spawners are `stage.ts:843` (a tool) and `tools.ts:147` (the prepare
  run). The dev server's spawners are `server/main.ts:612` (typecheck),
  `:640` (local client), `:668` (`xcrun simctl`), and three that run
  `output()`: `server/main.ts:693` (`simctl terminate`, with a
  `timeoutMs`), `server/rebuild.ts:444` and `server/control.ts:993`
  (both `sol` under bun, no `timeoutMs`). No other flux-side
  `command(` exists in `packages/cli/src`.
- Tests that hold today's behaviour: `asset-stage.test.ts:321-341` (bound
  kill, child ended by the test), `:343-361` (a tool exits and leaves a
  child: the test expects the child alive), `:803-828` (SIGTERM, Unix
  only); `dev-server-stop.test.ts`; `tests/process-tree.ts` (the sleeper
  helper); `forge/src/tests/process.rs:67-95` (a helper that re-runs the
  test binary, and a guard that kills on drop).
- CI runs forge tests on linux, linux-arm and windows, ore tests on
  windows (and on linux in the workspace run), and `sol test --only flux`
  (the flux and CLI `.test.ts` files) on the same three
  (`.github/workflows/ci.yml:124-173`, `:247-300`), and all of them on
  macOS in the one `macos` job (`ci.yml:438-500`, `macos-15`). CI runs
  on a push; a lane branch is never pushed, so the runs on a second
  desktop OS before the final review are by hand (see "Device runs").
  Ubuntu's `/bin/sh` is dash, so the guard's script runs under dash
  there; on this desktop `/bin/sh` is bash.
- Not in `Cargo.lock`: `command-group`, `process-wrap`, `win32job`, `nix`.
  In it: `libc 0.2.191`, `windows-sys 0.61.2` (which has
  `Win32_System_JobObjects`), `tokio 1.54.1`.

## Prior art

Read at the source on 2026-12-23 unless marked.

- libuv, `src/win/process.c` (Node's spawn on Windows): every child that
  is not detached is created `CREATE_SUSPENDED`, assigned to a job of its
  own with `KILL_ON_JOB_CLOSE`, then resumed with `ResumeThread`; the job
  handle is closed when the child exits. The job sets
  `SILENT_BREAKAWAY_OK`, so only the direct child is in it: Node does not
  kill grandchildren on Windows. Detached: `DETACHED_PROCESS |
  CREATE_NEW_PROCESS_GROUP`, no job. `src/unix/process.c`: detached calls
  `setsid()`.
- Node docs (`doc/api/child_process.md`, `options.detached`): on Unix the
  child leads a new group and session; on Windows it can outlive the
  parent. Deno (`ext/process/lib.rs`): `detached` calls `setsid` and
  turns kill on drop off. Bun (`bun-types`): `detached` is `setsid()` on
  POSIX and `DETACHED_PROCESS` on Windows. In all three "detached" means
  "outlives the parent", and none has an option that kills a tree.
- Python `subprocess`: `start_new_session` (`setsid`) and `process_group`
  (`setpgid(0, n)`, 3.11). Rust std: `CommandExt::process_group` (tokio
  1.54.1 forwards it, `process/mod.rs:790`); on Windows `raw_attribute`
  (the job list attribute) is unstable, and tokio's `spawn_with` is behind
  `tokio_unstable`.
- `process-wrap` 11.1.0 (the successor of `command-group`): Unix
  `process_group` plus `killpg`; Windows `CREATE_SUSPENDED`, a job with
  `KILL_ON_JOB_CLOSE` only, `TerminateJobObject`, the job's process count
  for "is it empty", and `NtResumeProcess` from ntdll to resume.
  `command-group` 5.0.1: last release 2023-11.
- Chromium `base/process/launch.h`: `new_process_group` (pgid = pid),
  `job_handle` on Windows (launch fails if the assignment fails),
  `kill_on_parent_death` on Linux (PDEATHSIG).
- tini: `-g` signals the child's group, `PR_SET_CHILD_SUBREAPER`, an
  optional PDEATHSIG. Bazel `process-wrapper-legacy.cc`: `setsid`, and
  `kill(-child_pid, SIGKILL)` both on a timeout and after the child
  exited; a subreaper on Linux.
- Linux `kernel/fork.c`: "Collect up signals sent to multiple processes
  that happen during the fork and delay them so that they appear to
  happen after the fork", and "Let kill terminate clone/fork in the
  middle". A group signal and a fork cannot miss each other.
- systemd: `KillMode=control-group` ends what is left of a unit when its
  main process exits (from memory, not re-read). cgroups need a delegated
  subtree, which a process outside systemd's manager does not have.

Probes on this Linux desktop (7.3 kernel), 2026-12-23:

- A group of about 2300 processes that fork without pause, killed with
  one `killpg`: nothing alive after it, five rounds of five.
- After the leader exited and was reaped, the group still exists while a
  member lives; `killpg` on an empty group answers ESRCH; a group that
  holds only a zombie counts as not empty.
- A child that called `setsid` survives the group kill but is still below
  the leader by its parent link until then; a child that double-forked and
  called `setsid` survives and has left the tree.
- A `/bin/sh` guard (bash here) that reads one line: at end of file it
  killed the group, after the line `done` it did not; starting it took
  1.3 to 1.6 ms. Run again in the plan review under `bash` and
  `bash --posix`, with the pipe read from the background subshell's own
  stdin and from a copy on descriptor 3: both forms work there. No dash,
  mksh or busybox is installed on this machine, so the form that POSIX
  requires (decision 6) is not yet run under them.

The shared shape: a new process group on Unix with a signal to the group;
a job with kill-on-close on Windows, the child created suspended, assigned,
resumed; the group is also ended when its leader exits (Bazel, systemd).
Deviations are decisions 2, 5, 6 and 7.

## Decisions

The hardest requirement: every process the child started ends with it,
also one being forked at the moment of the kill, and also when our own
process dies first. Its mechanism is settled in decisions 1, 5 and 6: a
kernel object that new processes join at creation and that is ended in
one call (a group signal, `TerminateJobObject`), not a walk of the process
table, which only narrows the race (`stop.ts:34-40` says so itself).

1. Chose a kernel group per child: a process group on Unix
   (`process_group(0)`, killed with `killpg`), a job object on Windows
   (`TerminateJobObject`). Rejected the walk alone (a fork during the walk
   escapes; an orphan on Unix leaves the tree). Rejected a new session
   (`setsid`): it needs `pre_exec`, which takes std off its `posix_spawn`
   path, and the group is all the kill needs. Rejected cgroups, PID
   namespaces and `PR_SET_CHILD_SUBREAPER`: Linux only, and the first two
   need rights we do not have everywhere; a subreaper makes the host reap
   unknown children with `waitpid(-1)`, which takes tokio's children's
   statuses.
2. Chose the option name `group` on `CommandOptions`, default `false`.
   Rejected `detached`, the item's suggestion: in Node, Deno, Bun and in
   our own API it means "outlives the parent", the opposite on Windows
   (libuv leaves a detached child out of the job). `group` with `detached`
   throws. Rejected `group` as the default: every reference starts a child
   in the caller's group, where a terminal's Ctrl+C and job control reach
   it.
3. Chose one `kill()`: on a grouped child it ends the group. So do
   `timeoutMs` and the drop at an engine teardown. Rejected a second
   method (`killGroup`): one way to say a thing; the single process is
   still reachable with `flux:process` `kill(pid)`.
4. Chose that the group ends when the child exits: what is left in it is
   killed then, and the status says so (`leftover`). Bazel and systemd do
   this. Rejected leaving the rest alive: it is the leak the item is
   about, reached by a tool that exits without waiting for its children.
   With it `output()` of a grouped child returns at the child's exit, not
   when the last holder of the pipe is gone.
5. Windows: create suspended, assign to a job with `KILL_ON_JOB_CLOSE`
   and no breakaway flag, resume. Rejected assigning without the suspend
   (the child can start a process first). Rejected libuv's
   `SILENT_BREAKAWAY_OK` (it leaves grandchildren out) and
   `BREAKAWAY_OK` (a descendant could leave). Resume by the documented
   route: a thread snapshot (`CreateToolhelp32Snapshot`), `OpenThread`,
   `ResumeThread`. Rejected `NtResumeProcess` (not documented, not in
   windows-sys) and the job list attribute (unstable in std). A job that
   cannot be made (the host sits in a job that forbids nesting) fails the
   spawn; no silent fallback. ore also sets `CREATE_NEW_PROCESS_GROUP`,
   so a console Ctrl+C does not reach the group on Windows either, and the
   owner ends it on both systems.
6. When our own process dies (a crash, SIGKILL): on Windows the job
   handle closes and the group dies. On Unix nothing does that, and a
   child in its own group no longer gets the terminal's Ctrl+C or hangup,
   so without more this item would make such orphans last longer. Chose a
   lifeline guard per group on Unix: a `/bin/sh` process, orphaned at
   once so nobody reaps it, in its own group, that reads one line from a
   pipe whose write end only we hold; end of file kills the group, the
   line `done` ends the guard. The script copies the pipe to descriptor
   3 before it backgrounds the reader (`exec 3<&0; ( read line <&3 ...
   ) &`): POSIX gives a background command of a shell without job
   control `/dev/null` as its stdin before any redirection, so a reader
   that uses the subshell's own stdin sees end of file at once under a
   strict shell and would kill the group it guards. The kill is
   `kill -s KILL -- -<pgid>`, the spelling POSIX gives. Rejected
   `PR_SET_PDEATHSIG` (Linux only,
   tied to the spawning thread, and it ends the leader only). Rejected a
   forked helper without exec (it keeps a copy of the host's memory and
   every open descriptor for the child's whole life). See maintainer
   question 3.
7. A process that leaves the group by its own call (`setsid`, `setpgid`)
   is not ended by the group kill on Unix. The CLI covers the part that
   is still below the child (decision 8). One that also left the tree (a
   daemon: double fork and `setsid`) is out of reach of every reference
   too; see maintainer question 4. On Windows nothing leaves a job
   without a breakaway flag.
8. `stopTree` stays, beside the group, as the one stop the CLI uses, in
   `packages/cli/src/lib/stop-tree.ts`: on Unix the freeze walk, then
   `child.kill()` (now the group), then SIGKILL to what was frozen; the
   walk finds what changed its group. On Windows it lists the tree for
   `gone` and calls `child.kill()`; the poll for orphans goes
   (`TREE_POLL_MS`, `TREE_QUIET_LOOKS`), the job covers it. Rejected
   moving the walk into forge's kill: a bounded heuristic is the caller's
   policy, and the low-level call does what it says. `reap` stays for
   what the server did not start through a handle.
9. Every flux-side spawner of the CLI passes `group: true`, all eight:
   the stage's tools and prepare run, the dev server's local client,
   typecheck and `simctl`, and the three `output()` calls
   (`simctl terminate`, and the two `sol` runs in `rebuild.ts` and
   `control.ts`, which have no timeout and today wait for the last
   holder of their pipes). The stage's `supervise` kills through
   `stopTree`.
10. The bun side keeps `killTree` (bun has no job or group kill to use),
    and the two bun kills named in the symptom call it.
11. Placement: `ore::child` holds the per-OS part, `forge::subprocess`
    the portable core, the plugin marshals. The OS code of
    `forge/src/subprocess.rs` and `forge/src/process.rs` moves to ore in
    this item (both files are this item's area; maintainer decision of
    2026-12-22). `descendants` and `kill` stay in forge: they are the same
    code on every system over sysinfo and `ore::signal::send`. The
    `cfg(windows)` of `forge/src/intl/zone.rs` moves too, as a fact of
    the facility it describes: `ore::timezone::offset_follows_date() ->
    bool` (false on Windows, where `local_offset_at` answers the present
    offset for every date), and forge takes one or three samples by it.
    It is not this item's area, but it is Windows code and this lane has
    the Windows run; with it every `cfg(unix)` and `cfg(windows)` of
    forge has an owner. [mediacodec-into-ore](mediacodec-into-ore.md)
    owns the rest: `video/` and `video/transport.rs:129` move there, and
    `net.rs:623`, `path.rs:59`, `p2p/endpoint.rs:1526` and the build
    facts are its named exceptions.
12. No new crate: `process-wrap` and `win32job` have one publisher each,
    `command-group` is unmaintained; the per-OS part is about 250 lines
    over `libc` and `windows-sys`, which the tree holds.
13. The observables: `Child.group` (`"process-group"`, `"job"` or `null`)
    and `leftover` on the status. Rejected a count or a pid list of what
    was left: Unix has no cheap, exact one.
14. The moved process-wide settings are `ore::heap` and `ore::crash`,
    and this lane merges before mediacodec-into-ore's. Rejected
    `ore::process` (that plan's first proposal): ore names a module for
    its facility, and a module of unrelated settings has none.
15. Before the final review the Windows PC runs every test and the Mac
    mini the ore and forge ones; the flux and CLI tests on macOS are
    CI's `macos` job at the wave's push. Rejected a full run on the Mac
    mini: its free disk (6.6 GiB) does not hold the builds.

## Decisions that need the maintainer

The plan goes ahead with each recommendation.

1. **The names.** The item says "Node's detached". `detached` exists
   (`subprocess.d.ts`, "the child outlives this engine") and means the
   opposite. Recommendation: `group?: boolean` on `CommandOptions`,
   `group: "process-group" | "job" | null` on `Child`, and
   `leftover: boolean | null` on `CommandStatus` and `CommandOutput`.
2. **The group ends when the child exits.** Scenario: a tool starts a
   helper in the background and exits 0. Today the helper lives on and
   `asset-stage.test.ts:343-361` asserts that. With decision 4 it is
   killed, the conversion still succeeds, and the stage logs
   `<path>: the tool left processes running; they were ended`.
   Recommendation: do it; that test is inverted.
3. **The lifeline guard on Unix.** Scenario: `sol run` is killed with
   SIGKILL, or the stage crashes, while a tool or the local client runs.
   On Windows the job ends them. On Unix they stay, and since they are in
   their own group, closing the terminal no longer ends them either. The
   guard costs one short `sh` per grouped child (about 1.5 ms here) and
   puts a shell one-liner into `ore/src/child.rs`. The other choice
   documents the difference and reports it (`endsWithHost: false`).
   Recommendation: build the guard.
4. **A daemon stays.** A descendant that double-forks and calls `setsid`
   has left the group and the tree (probe above). Only a cgroup holds it,
   and only where systemd delegates one; macOS has nothing. Node, Bazel
   without its sandbox, tini and process-wrap do not reach it either.
   Recommendation: accept it as the limit of Unix, state it in the
   `.d.ts`, and assert the facts in a test (the `setsid` child is ended
   through `stopTree`; the daemon is ended by the test's guard).
5. **The dev server's children are grouped.** On Unix the local client
   and the typecheck no longer get the terminal's Ctrl+C themselves; the
   server's stop ends them, as it does on Windows today
   (`packages/cli/src/main.ts:137-139`). Recommendation: do it.
6. **mallopt and the crash filter move to ore.** `forge::process`
   `return_large_allocations` and `report_crashes` are OS code with four
   callers (`flux/src/bin/flux.rs:74,85`, `fluxrt.rs:37`,
   `lattice/src/lib.rs:2036,2039`). Recommendation: move them now, as
   `ore::heap::return_large_allocations` and `ore::crash::report_crashes`;
   the callers call ore (a host concern). New public ore names;
   mediacodec-into-ore's plan agrees on this owner and these names (not
   `ore::process`: ore names a module for its facility, as `threads`,
   `signal` and `tty`). With them `ore::timezone::offset_follows_date`
   (decision 11).
7. **CLAUDE.md, the exact text** (a change to a file of rules). In the
   ore entry, after "the terminal (stdin as a terminal, its lines or
   raw-mode keys, raw mode)," add "a child's process group (a process
   group with a lifeline guard on Unix, a job object on Windows), the
   allocator's return threshold and the crash line,". The forge entry's
   sentence "Its remaining OS code ... moves to ore next" is
   mediacodec-into-ore's to write: this lane merges first and leaves it
   as it is. Recommendation: this text.
8. **The guard's shell on Android.** `"subprocess"` is a base capability
   there, so `group: true` starts `/system/bin/sh` (mksh), and CI builds
   no Android. Recommendation: the script alone is run once under mksh
   with `adb shell` (end of file kills a `sleep` in its own group, the
   line `done` does not), in the tablet session mediacodec-into-ore
   already has; five minutes, nobody there. Whether a process may be
   started at all on iOS was not checked; `adopt` is reached only after
   a spawn that worked.

## Design

### ore: `ore/src/child.rs` (question 2: per-OS code)

```rust
/// What `group` makes here: "process-group" on Unix, "job" on Windows.
pub const GROUP_KIND: &str;
/// How long `adopt` waits for the guard's shell to hand off (Unix).
pub const GUARD_START: Duration; // 1 s
/// Before spawn: its own group, no console Ctrl+C (was forge's cfg lines).
pub fn detach(command: &mut std::process::Command);
/// Before spawn: the child will lead a group (`adopt` after the spawn).
pub fn group(command: &mut std::process::Command);
pub struct Group { .. } // Send, not Clone
impl Group {
  /// After spawn, with the child's pid. Err: the caller kills the child.
  pub fn adopt(pid: u32) -> std::io::Result<Group>;
  /// End every process in it. Only while the leader is not reaped.
  pub fn kill(&self);
  /// The leader exited and was reaped just now: end what is left;
  /// whether anything was.
  pub fn end(self) -> bool;
}
impl Drop for Group // kill, unless ended
/// The name of the signal that ended a process (Unix), else None.
pub fn exit_signal(status: &std::process::ExitStatus) -> Option<String>;
```

- Unix: `group` is `process_group(0)`. `adopt` starts the guard:
  `sh -c '<script>' guard <pgid>`, stdin a pipe, in its own group; the
  script copies stdin to descriptor 3, backgrounds a subshell that reads
  from 3, and exits (decision 6), and `adopt` waits for that exit
  within `GUARD_START` (a poll of `try_wait` every `GUARD_POLL`, a named
  constant), else kills it and fails. The wait is on the caller's
  thread, the one that spawns: about 1.5 ms when the shell is healthy,
  `GUARD_START` at worst, and the `.d.ts` says so.
  The shell is `/system/bin/sh` on Android, `/bin/sh` elsewhere. `kill`
  is `killpg(pgid, SIGKILL)`, ESRCH ignored. `end` is the same call, true
  when it found the group; then the line `done` to the guard. The pid
  reuse rule is the type's: `kill` and `Drop` run while the leader is not
  reaped (its pid is then the group's id and cannot be given out); `end`
  runs in the same poll as the reap, and the comment states the bound
  (the pid counter would have to wrap in that time).
- Windows: `group` sets `CREATE_SUSPENDED | CREATE_NEW_PROCESS_GROUP`.
  `adopt` opens the process, creates the job, sets the limit, assigns,
  resumes. `kill` is `TerminateJobObject`. `end` reads the job's pid list,
  ignores the leader's pid, terminates, closes. `Drop` terminates and
  closes. Features added to ore's windows-sys pin:
  `Win32_System_JobObjects`, `Win32_System_Diagnostics_ToolHelp`,
  `Win32_Security`.
- Other targets: `adopt` answers `Unsupported`.
- `ore/src/heap.rs` and `ore/src/crash.rs`: the moved code, unchanged;
  the crash test moves to `ore/src/tests/crash.rs`, and forge's
  windows-sys features that only it used move to ore's manifest. After
  it `forge/Cargo.toml` has no `libc` and no `windows-sys` table
  (`:357-365` today).
- `ore/src/timezone.rs`: `pub fn offset_follows_date() -> bool`, beside
  `local_offset_at`, with a test in `ore/src/tests/timezone.rs`;
  `forge/src/intl/zone.rs` loses its four `cfg` lines and takes the
  first sample alone where it answers false.

### forge: `forge/src/subprocess.rs` (question 4: the same code everywhere)

- `CommandSpec.group: bool`; `StatusData.leftover: Option<bool>` and
  `CommandOutput.leftover: Option<bool>`; `Child::group_kind() ->
  Option<&'static str>`.
- `spawn`: `ore::child::group(command.as_std_mut())` or `detach`, spawn,
  `Group::adopt(pid)`; on Err the child is dropped (kill on drop) and the
  message is `failed to spawn <cmd>: no process group: <e>`.
- `Supervisor` holds `group: Option<Group>` declared before `child`, so a
  drop kills the group before the leader. A kill request calls
  `group.kill()` or `start_kill`. At exit: `leftover = group.end()`.
- `run_output` with `group`: reads both pipes while it waits for the
  exit, ends the group at the exit, and on the timeout kills the group
  before it drops the child. Without `group` it is unchanged.
- No `cfg` is left in `subprocess.rs` and `process.rs`; `exit_signal` is
  ore's.

### flux: `flux/src/forge_plugins/subprocess.rs` (question 1: marshalling)

`parse_spec` reads `group`; `group` with `detached` throws
`A detached child cannot be a group; drop one of the two`. `child_handle`
defines `group`. The header comment lists the option.

### `packages/flux-types/modules/subprocess.d.ts`

```ts
/**
 * Start the child as the head of a group that holds every process it
 * starts: a process group on Unix, a job object on Windows. `kill()`,
 * `timeoutMs` and an engine teardown then end the whole group, also a
 * process forked at that moment. The group ends when the child exits:
 * what is left in it is killed, and the status says so (`leftover`). It
 * also ends when this process dies. A console Ctrl+C does not reach the
 * group; the owner ends it. A grouped child that reads the terminal is
 * stopped by the system (Unix). Not ended on Unix: a process that left
 * the group itself (`setsid`, `setpgid`). Cannot combine with
 * `detached`. Default false: the child shares this process's group.
 */
group?: boolean
```

On `Child`: `/** What holds the child's processes: "process-group"
(Unix), "job" (Windows), or null without the group option. */
group: "process-group" | "job" | null`, and `kill()` reads "Request
termination (SIGKILL / TerminateProcess); of the whole group for a
grouped child". On `CommandStatus` and `CommandOutput`: `/** Whether the
group still held a process when the child exited (one that exited and was
not yet reaped counts); they were killed. null without the group option.
*/ leftover: boolean | null`.

### CLI (`packages/cli`)

- `src/lib/stop-tree.ts`: `Proc`, `stopTree`, `gone`, the freeze and
  `killAll` move here from `server/stop.ts`; the Windows branch loses its
  poll. `server/stop.ts` keeps `reap` and `orderlyStop` and imports them.
- `src/stage/process.ts`: `Supervised.kill(reason): Promise<void>` calls
  `stopTree(child, TREE_STOP_MS)`; after a kill `done` also waits
  `gone(stopped, CHILD_EXIT_WAIT_MS)`. The header comment's "Such a
  process is not killed here" goes. `OUTPUT_DRAIN_MS` stays for a holder
  that left the group.
- `src/stage/stage.ts`, `tools.ts`: `group: true`; `stop()` awaits every
  kill under one `TREE_STOP_MS`; a `leftover` status logs the line of
  question 2.
- `src/server/main.ts`: `group: true` at `:612`, `:640`, `:668`, `:693`;
  `src/server/rebuild.ts:444` and `src/server/control.ts:993` the same.
- `src/test/main.ts:316` and `src/lib/assets.ts:44`: `killTree(proc.pid)`.
- Bounds: `TREE_STOP_MS` and `CHILD_EXIT_WAIT_MS`
  (`src/lib/shutdown-bounds.ts`) serve the stage too; their comments say
  so. No new wait without a bound.

### Docs

`okf/design/platform-layering.md` (the forge line under "Today": its
clause on process facts and subprocess only), `CLAUDE.md` (maintainer
question 7), the crate doc of `ore/src/lib.rs` (the three modules and
the time zone fact), `forge/src/lib.rs` (only if it names the moved
code; its sentence on what is left is mediacodec-into-ore's),
`packages/cli/agents/tools.md` (a tool's processes end with it).

## Overlap with the wave

Agreed in the wave's plan review (2026-12-23).

- [mediacodec-into-ore](mediacodec-into-ore.md): no shared code file and
  no base commit. The two inventories of forge's OS code agree, and
  every site has one owner: this item `subprocess.rs`, `process.rs`,
  `process/crash.rs` and `intl/zone.rs`; that item `video/` with
  `video/transport.rs`; the rest are that item's named exceptions. Both
  edit `ore/Cargo.toml` (here the `windows-sys` features, there the
  `ndk` and `rustix` lines), `ore/src/lib.rs` (the module list and the
  crate doc), `forge/Cargo.toml` (here the `libc` and `windows-sys`
  tables go, there `ndk`, `ndk-sys` and `rustix`), `forge/src/lib.rs`,
  `CLAUDE.md` and `okf/design/platform-layering.md`. Fixed order: this
  lane merges first; each edits its own clause; mediacodec-into-ore
  merges second and writes the sentence on what is left in forge, the
  "Exceptions" heading and the audit's comment. The working copy of
  `okf/design/platform-layering.md` on `main` holds another session's
  uncommitted edit: the integrator stashes it for the merge (GUARDRAILS
  section 4, step 6).
- [2d-hull-mesh-bake](2d-hull-mesh-bake.md) builds the stage's chain
  (`then`) and edits the same functions of
  `packages/cli/src/stage/stage.ts` (`runTool`, `convertOne`, `stop`)
  and `rules.ts`. Fixed order: this item is on the integration branch
  before that item starts its stage step, and the sprites lane rebases
  there for it. A later step of a chain is started by the same
  `runTool`, so it is grouped, bounded and stopped as the first: one
  `supervise`, no second spawner.
- [2d-skeletal-sprites](2d-skeletal-sprites.md) adds a tool
  (`packages/2d/tools/skeleton.ts`) and changes no stage code.
- `packages/cli/agents/tools.md`: this item (a tool's processes end with
  it) and 2d-hull-mesh-bake (a tool as a later step); different
  sentences.
- Outside the wave: `lane/tap-aim` (uncommitted in its worktree) edits
  `lattice/src/lib.rs`, where this item changes two calls (`:2036`,
  `:2039`).
- The other three items share no file.

## Tests

Every test that starts processes holds them in a guard that kills by pid
and start on drop (the `Helpers` pattern of `forge/src/tests/process.rs`),
on every system.

- ore, `ore/src/tests/child.rs` (helper: the test binary run again;
  on Linux CI the guard runs under dash):
  a group kill ends a child and its grandchild; a storm of processes that
  keep starting processes leaves none; `end` answers true with a
  grandchild left and false with none; a drop kills; a host process that
  adopted a group and is killed hard takes the group with it within a
  bound; after `end` no guard is left (Unix); a `setsid` child survives
  the group kill (Unix, the stated limit); a breakaway spawn inside the
  job fails (Windows); `exit_signal`.
- forge, `forge/src/tests/subprocess.rs` (new): `run_output` with `group`
  and a timeout ends the grandchild; a grouped child that exits and
  leaves a pipe holder returns at once with `leftover`; a dropped
  supervisor ends the group.
- flux, `flux/tests/subprocess.test.ts`: `group` by platform; `kill()`
  ends the grandchild; `leftover` true and false; defaults are `null`;
  `group` with `detached` throws.
- CLI: `asset-stage.test.ts` asserts the grandchild is gone after the
  bound kill and after SIGTERM, and that a tool's leftover child is ended
  and logged; `dev-server-stop.test.ts` runs against the moved module,
  plus a `setsid` grandchild ended by `stopTree` (Unix);
  `tests/process-tree.ts` takes a `group` flag.

CI runs all of them on linux, linux-arm, windows and macOS (ore on Linux
in the workspace run, the rest of macOS in the `macos` job), at the
wave's push. Before the final review the Windows PC runs them by hand,
and the Mac mini the ore and forge ones (see "Device runs").

## Device runs and measurements

- This desktop: the tests, and release numbers for the spawn path: a
  release `flux` starts a trivial command 200 times with `group` off
  (before and after the change) and on; median and worst. About 30
  minutes, nobody there.
- Windows PC: the same tests and numbers (the thread snapshot is the
  cost to read), and one check of Ctrl+C in a console during `sol assets`
  with a slow tool: the tool ends through the stage. About 45 minutes; 5
  of them with someone there unless the check can be scripted.
- Mac mini over ssh: `cargo test -p ore` and the forge subprocess tests
  (`cargo test -p forge subprocess`, default features), and the release
  numbers if the disk allows a release `flux`. About 30 minutes, nobody
  there, no screen. The machine has 6.6 GiB of free disk (2026-12-23):
  check `df` first, build in one target directory, remove it after; the
  flux and CLI tests on macOS are left to CI's `macos` job at the wave's
  push, and the report says so.
- Android: the guard's script alone under mksh (maintainer question 8).
  No iOS run.

## Done looks like

- A tool killed at its bound, stopped by the stage, or left behind by a
  stage that died leaves no process, on Linux, Windows and macOS, a
  process forked at that moment included; the stage tests assert it.
- A grouped child that exits takes what it left with it, and the status
  and the stage's log say so.
- `forge/src/subprocess.rs`, `forge/src/process.rs` and
  `forge/src/intl/zone.rs` hold no `cfg`, and `forge/Cargo.toml` no
  `libc` or `windows-sys`.
- The stage and the server share one `stopTree`.
- The tests pass on Linux, on the Windows PC and (ore, forge) on the
  Mac; the release numbers are in the report; the audit and clippy are clean; the `.d.ts` and docs are
  updated; the item is in `okf/done/` with the index regenerated.

## Steps

1. ore: `child.rs` (`detach`, `exit_signal` moved; `group`, `Group` on
   Unix with the guard), its tests on Linux.
2. ore: `Group` on Windows; the tests on Windows.
3. ore: `heap.rs` and `crash.rs` moved from forge, callers switched;
   `timezone::offset_follows_date` and forge's `intl/zone.rs` over it.
4. forge: `group` in `CommandSpec`, the supervisor, `run_output`,
   `leftover`; tests.
5. flux: the option, `Child.group`, `leftover`, the `.d.ts`; tests.
6. CLI: `lib/stop-tree.ts`, `supervise` and `stop()`, `group: true` at
   all eight spawners, the two bun kills; tests.
7. Docs and the layering note.
8. The runs on the Windows PC and the Mac mini, the release numbers.
