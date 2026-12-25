---
title: A dev server acks a shutdown but its processes stay up
description: POST /__control__/shutdown answers {ok:true} and closes the listeners, but a process of the server stays up (seen with sol server --file --lan and with sol run) and in one run ignored SIGTERM, so a caller must kill it by pid; the server must exit after the ack.
created: 2026-12-21
completed: 2026-12-22
---

# A dev server acks a shutdown but its processes stay up

## Symptom

Two runs on Linux on 2026-12-21 showed it:

- `bun run sol server <entry> --file --lan --port <N>`: `POST
  /__control__/shutdown` answered `{ok: true}` and the port closed. The
  server's three processes stayed up and ignored SIGTERM, so the caller
  ended them with `kill -9`.
- `bun run sol run <entry> --project --port <N>`: the shutdown was acked,
  and the control API stopped answering. A flux server process stayed up.
  The caller stopped its processes by pid. No `live.json` was left behind.

- A third run, `sol server --file --lan`, again: after the ack the `bun
  run sol server` process, the `sol server` bun process and the `flux
  /tmp/sol-dev-server-<pid>.js` process all stayed up, and all three
  ignored SIGTERM; `kill -9` ended them.

CLAUDE.md tells agents to stop a server with this call and to signal by
pid only when the server is wedged. If a normal shutdown leaves processes
behind, every agent run leaks processes or needs the fallback.

## Done looks like

- After the ack, every process the server started has exited within a
  bound: the bun server, the local client and every flux process it
  spawned. The bound is a named constant. What did not exit in time is
  killed, and the server says so in its log.
- SIGTERM to the server process ends it the same way.
- A test starts a server in each mode (`sol server --file`, `sol run
  --project`, with `--lan`), shuts it down over the control API, and
  checks that no process of it is left. It runs on Linux and on one more
  desktop OS.

- Folded in on 2026-12-21: a closed `flux:http` server ends within a
  bound (`close()` returns the drain and reports what it dropped; a
  header read bound and an idle keep-alive bound, each a named default
  with a knob), and a signal goes back to its default action when its
  last `flux:process` listener is removed.

## Involves

- `packages/cli/src/server/control.ts`: the `/__control__/shutdown` case,
  `shutdownHooks.release` and `closeListeners`.
- Find what keeps the process alive after `closeListeners`: a child
  process, a socket, a timer, a watch, or a signal handler that swallows
  SIGTERM. Check whether the `--lan` and `server` paths install their
  shutdown hooks the same way `run` does.

## Findings

Reproduced on Linux on 2026-12-21, release `flux` from `dist/`, own server
on port 34896, 13 runs. Every run answered `{ok:true}`.

| Run | State at the shutdown | Result |
|---|---|---|
| `sol server --file --lan` | idle | all three processes gone in under 3 s |
| the same | during the first bundle and `sol check` | gone |
| the same | a websocket client connected | gone |
| the same | a websocket peer that never answers the close | gone (flux drops it: "websocket close timed out") |
| the same | an idle keep-alive connection | gone |
| the same | a `/settle` request in flight (no client) | gone |
| the same | a `/logs?wait=8000` long-poll in flight | gone only when the poll ended, 7 s later |
| the same | a `/logs?wait=30000` long-poll in flight | all three still up after 5 s; SIGTERM ignored |
| the same | a request whose headers never finish | all three up until `kill -9` (16 s watched); SIGTERM ignored |
| `sol run --project --lan` | idle, local client connected | gone, client included |
| SIGTERM to the wrapper, to `sol`, to `flux` | idle | gone in 0.02 s each |
| SIGTERM to the wrapper | a request whose headers never finish | all three up until `kill -9` |

So the server does not hang by itself. It hangs when a request is in
flight at the shutdown. Two causes, one per symptom:

1. **Why the processes stay.** The server has no exit of its own:
   `release` and `closeListeners` drop handles and the process ends when
   the engine loop goes idle (`server/main.ts`, the comment above
   `release`). `Server.close()` is graceful (`forge/src/http.rs`, `drive`):
   after the stop it awaits each open connection with no bound, so a
   request in flight holds the loop. A `/logs` long-poll holds it for up
   to `MAX_WAIT_MS` (30 s; the MCP bridge and agents use it), and a
   connection whose request never completes holds it for good, because
   the HTTP/1 connections have no header read timeout. Evidence: the
   surviving `flux` held one `ESTAB` socket on the server port, and the
   8 s poll run ended exactly with the poll.
   The `sol server` bun process stays because it awaits `proc.exited` of
   `flux` (`packages/cli/src/main.ts`, `launchServer`), and the `bun run`
   wrapper stays because it waits for `sol`. Neither is stuck by itself.
2. **Why SIGTERM is ignored.** `release` unsubscribes the server's SIGINT
   and SIGTERM listeners (`for (let off of signalOffs) off()`).
   `forge::process::SignalStream` is `tokio::signal::unix`, and tokio
   never puts the default disposition back once a handler is installed.
   After `release` the signal is still caught and nobody listens:
   `/proc/<flux>/status` showed `SigCgt: 00000001000044ca` (SIGINT and
   SIGTERM caught) on the stuck process. `bun run` forwards the signal to
   `sol`, `sol` relays it to `flux` (`proc.kill("SIGTERM")`), `flux`
   drops it, and both parents keep waiting. A SIGTERM before the
   shutdown runs `shutdown()` and then meets cause 1.

Which request was in flight in the three original runs is not recorded
and cannot be recovered; a log follower or a device client's request fits
both the `--lan` and the `run` reports.

Other facts found:

- A child that flux did not start itself outlives a kill of its parent:
  `sol check` and `sol bundle` are `bun` processes that start `tsc` and
  the compiler, and `Child.kill()` (SIGKILL / TerminateProcess) ends one
  pid. The bundle children run through `output()`, which gives no handle.
- `flux:process` `exit()` does not run `kill_on_drop`, so an explicit
  exit must end the children itself.
- On Windows `SignalStream::open("SIGTERM")` fails ("unsupported signal
  on this platform"), so every server start there logs an error, and
  bun's `proc.kill("SIGTERM")` is a hard TerminateProcess (to confirm in
  the Windows run): the relay would cut the server before `release`.
- `sol run` works under `SDL_VIDEODRIVER=offscreen` on Linux (client
  connected, shutdown clean), so the run mode is testable without a
  display.
- Three stale `/tmp/sol-dev-server-<pid>.js` files from the earlier
  `kill -9` runs are still in `/tmp` on the dev machine.
- The marshal of `which` in flux:subprocess also answered `undefined` for
  a tool not on PATH, against its `string | null` (the third review); it
  goes through `marshal::or_null` too.

Closing, 2026-12-22:

- The maintainer's three looks at the Windows PC's console passed: Ctrl+C
  in a running `sol server` stops all its processes, with no kill line; a
  flux script that subscribed to SIGINT and removed its listener ends on
  Ctrl+C; one that keeps its listener survives quick presses.
- The Windows runs (at `d0956f1a`, `166b0b21` and `325c7d6b`) found what
  the implementation notes below record (the offscreen client, `git` off
  PATH, `null` bindings, the leftover line), each fixed on the lane.
- The reviews: the first asked for the bound fixes and the stop module,
  the second for the framing reader's removal (option A), the third
  passed with `which` and the "queued" wording, both fixed.

## Prior art

- **Vite** (`server.close()`, `bindCLIShortcuts`, the SIGTERM handler):
  the dev server tracks its open sockets and destroys them on close, and
  the CLI ends with `process.exit()` in a `finally`. It does not wait for
  the loop to drain.
- **Node**: `server.close()` only stops accepting and waits for the
  connections; `closeIdleConnections()` and `closeAllConnections()` are
  the bounded half. Removing the last listener of a signal brings the
  default disposition back. On Windows SIGTERM is never delivered, and
  SIGHUP stands for a closed console.
- **Bun**: `server.stop()` returns a promise for the drain;
  `server.stop(true)` closes the active connections.
- **Deno**: `server.shutdown()` is graceful with no bound; the force is
  the AbortSignal, and the process end is `Deno.exit`.
- **Children**: Playwright's `gracefullyClose` / `killProcessAndCleanup`
  gives a grace, then kills the tree: `process.kill(-pid)` on a process
  group on unix, `taskkill /pid <pid> /T /F` on Windows. execa has
  `forceKillAfterDelay` (SIGTERM, then SIGKILL after 5 s). `docker stop`
  and systemd use the same ladder (10 s, 90 s). watchexec's process-wrap
  uses a process group on unix and a Job Object on Windows.

The shared shape: an orderly stop is a decision with a deadline. Close,
give what is open a bounded time, kill what is left, say so, and end the
process with an explicit exit.

## Plan

The maintainer folded the two engine faults into this item (2026-12-21):
the unbounded close of `flux:http`, and the signal that stays caught
after its last listener. The item has three parts, in this order: A
(`flux:http`), B (signals), C (the dev server, on top of A and B), one
commit each on the lane.

### A. `flux:http`: a bounded server

Prior art for the shape. Bun: `server.stop(closeActiveConnections?)`
returns a promise, and `idleTimeout` is a serve option. Deno:
`server.shutdown()` returns a promise for the drain, the force is the
abort signal. Node: `server.close()` waits, `closeAllConnections()` is
the force, and `headersTimeout` (60 s) and `keepAliveTimeout` (5 s) are
the bounds; `keepAliveTimeout` counts only between requests, where Bun's
`idleTimeout` also cuts a request that is silent, a known trap for a
long-poll. hyper: `http1::Builder::header_read_timeout` (30 s by
default, with a timer set) and nothing for an idle connection.
Our surface models Bun's `Bun.serve`, names the method `close`, and
spells every time knob `...TimeoutMs` (`timeoutMs`,
`firstStreamTimeoutMs`), with `Infinity` for "none" (`backpressureLimit`).

Decisions:

A1. **`close()` returns the drain, and takes its bound.**
    `close(options?: { timeoutMs?: number }): Promise<{ dropped: number }>`.
    It stops accepting, asks every connection to end (as today), and
    resolves when the listeners and every connection are gone, the
    WebSocket and p2p ones included. A connection still open after
    `timeoutMs` is dropped. The default is `CLOSE_DRAIN_TIMEOUT` (10 s,
    above the 3 s + 3 s a stopping WebSocket gets); `Infinity` waits
    without bound; `0` is the force (Bun's `stop(true)`, Node's
    `closeAllConnections()`); anything else throws a TypeError.
    `dropped` is the observable: how many connections the bound had to
    cut. A second call returns the same promise, and a smaller
    `timeoutMs` pulls the deadline in, so `close()` then
    `close({ timeoutMs: 0 })` is Node's `close()` plus
    `closeAllConnections()`. A dropped WebSocket gets `close` with 1006,
    as a dead peer does today. The promise holds nothing by itself: an
    engine with nothing else left goes idle when the last connection
    ends, awaited or not.
    Rejected: a boolean argument as in Bun (a second spelling of
    `timeoutMs: 0`); a separate `closeAllConnections()` (two calls for
    one concept, and no place for the bound); renaming `close` to
    `stop` or `shutdown` (the name is ours already, and Node's);
    resolving with nothing (the caller could not tell a clean drain from
    a cut one).
A2. **A header read bound.** Serve option `headersTimeoutMs` (Node's
    name in our spelling), default `HEADERS_TIMEOUT` (30 s, hyper's
    own default), a positive number or `Infinity`. It bounds the time
    from the first byte of a request to the end of its headers, on
    HTTP/1 with and without TLS and over p2p, through hyper's
    `header_read_timeout` with hyper-util's `TokioTimer` (hyper-util is
    in forge with its `tokio` feature). The observable is the warning
    the connection's end already logs (`[flux] serve connection error`).
    HTTP/2 frames its headers itself; its dead-peer bound is A3.
A3. **An idle keep-alive bound.** Serve option `keepAliveTimeoutMs`
    (Node's name and Node's meaning), default `KEEP_ALIVE_TIMEOUT`
    (10 s; Node has 5 s, Bun 10 s), a positive number or `Infinity`. A
    connection with no request in flight for that long is closed
    gracefully. A request in flight is never cut by it, however silent,
    so a long-poll and a slow handler are safe. forge counts the
    requests in flight per connection (up when the service is called,
    down when the response body is dropped) and `drive` arms the timer
    at zero; on HTTP/2 the count is the open streams. An upgraded
    WebSocket is not an HTTP connection any more and keeps its own
    bounds. No log line: an idle close is the normal end of a
    connection.
A4. **Left out on purpose:** a bound on a request in flight (Node's
    `requestTimeout`). How long a handler or a body may take is the
    app's to decide; the drain bound is what cuts it at a close. The
    docs say so.

Mechanism (forge, engine-free): `ServerShared` grows from the latched
`watch<bool>` to a three-state watch (running, draining, dropping) plus
a count of open connections. Each accepted connection holds a guard from
the accept to its end; an upgrade hands the guard to the socket's tasks.
`drive` and the socket loops return on "dropping". `ServerShared::close
(deadline)` yields the number dropped. The limits travel in one
`ServeLimits { headers_timeout, keep_alive_timeout }` that the tests set
small. The flux plugin only parses the options and wraps the future.

Files: `forge/src/http.rs`, `forge/src/websocket.rs` (the guard and the
drop state), `flux/src/forge_plugins/serve.rs`,
`flux/src/forge_plugins/websocket.rs`,
`packages/flux-types/modules/http.d.ts` (and its two WebSocket close
sentences, which give 10 s and 3 s for the same answer wait: check them
against `CLOSE_GRACE` and `CLOSE_ANSWER_GRACE` and state what is true),
the flux pages under `docs/` and the AGENTS file that describe `serve`.

Tests, forge (`forge/src/tests/http.rs`, real sockets, small limits):

- half a header block: the server closes the connection at the header
  bound; a complete request before the bound is served.
- an idle keep-alive connection closes at the keep-alive bound; a
  handler that stays silent for three times the bound is still answered.
- `close` with nothing open resolves at once with 0; with a request in
  flight it resolves when the response went out, 0 dropped.
- `close` with a stalled peer resolves at the deadline with 1 dropped;
  with deadline 0 at once; a second call with a shorter deadline wins.
- an open WebSocket and an HTTP/2 connection over TLS are counted and
  end inside the bound.

Tests, flux (`flux/tests/http.test.ts`): `close()` resolves
`{ dropped: 0 }`; a stalled `flux:net` peer and
`close({ timeoutMs: 200 })` resolve `{ dropped: 1 }` and the test file
ends (the engine goes idle); `headersTimeoutMs` and `keepAliveTimeoutMs`
close the socket as seen from a `flux:net` client; a wrong value for
each of the three throws a TypeError.

### B. Signals: the default comes back

Node's contract: when the last listener of a signal goes, the signal
does what it did before any listener. Today it is caught and dropped for
the rest of the process, on unix (tokio never uninstalls its handler)
and on Windows (tokio's console handler, once set, answers every
Ctrl+C).

B1. **Unix.** A process-wide count of live `SignalStream`s per signal.
    At the first open of a signal, one more action is registered beside
    tokio's, through `signal_hook::low_level::register`: when the count
    is zero it calls `signal_hook::low_level::emulate_default_handler`
    (reset to the default, raise), else it does nothing and tokio
    delivers as today. `SignalStream` counts up in `open` and down in
    `Drop`. The action reads one atomic and calls a function signal-hook
    documents as safe in a handler; the implementer confirms that in the
    docs of 0.3.18 before writing the one `unsafe` call. Rejected:
    resetting the disposition with `libc::signal` at the last drop
    (tokio installs once per signal and would never see it again, so a
    later listener would never fire).
B2. **Windows.** The same contract for the one signal there, SIGINT
    (Ctrl+C): after tokio's console handler, ore registers its own
    (`SetConsoleCtrlHandler`; Windows calls the last one first, on a
    thread of its own). With the count at zero it ends the process with
    `STATUS_CONTROL_C_EXIT`, the default; else it returns FALSE and
    tokio's handler runs. SIGTERM does not exist on Windows and stays an
    error from `open`.
B3. **Placement.** The OS half (tokio's unix signal, the count, the
    action, the console handler) moves to a new `ore::signal`, and
    `forge::process::SignalStream` keeps its name and contract over it,
    as `forge::process::home_dir` sits over `ore::folders`. CLAUDE.md's
    placement rule 1 asks for this: new per-platform code goes to ore,
    and existing OS code moves when a feature touches it. So the new
    edge to `signal-hook` (`=0.3.18`, the lock's version, unix only) is
    ore's, not forge's. See open question 1.

Files: new `ore/src/signal.rs`, `ore/Cargo.toml` (tokio's `signal`
feature, `signal-hook` under `cfg(unix)`, `Win32_System_Console` on
windows-sys), `forge/src/process.rs`, `forge/Cargo.toml` if its tokio
`signal` feature is then unused, the doc of `on` in
`packages/flux-types/modules/process.d.ts`, `.github/TOOLCHAIN.md` only
if it lists crate pins.

Tests:

- ore, unix, an integration test that runs a helper process (a signal
  ends the process under test, so it cannot be the test binary itself):
  the helper opens a stream for SIGTERM, drops it, reports ready; the
  test sends SIGTERM and expects death by SIGTERM. A second helper keeps
  the stream: it receives the signal and exits 0. A third opens, drops
  and opens again: the listener fires (the action passes when the count
  is back above zero).
- flux (`flux/tests/process.rs`, a cargo integration test, since it
  observes the process): a script that calls `on("SIGTERM")`, then the
  unsubscribe, then waits on a timer, dies by SIGTERM when signalled.
- Windows: a unit test of the handler's decision (count to answer). A
  real Ctrl+C cannot be raised for another process from a test; it is a
  look for the maintainer on the PC (see the Windows run).

### C. The dev server

C1. **The server still ends by `exit(code)`.** With A, the close is
    bounded and observable, so the server now drains: `finish` is
    `await server.close({ timeoutMs: SHUTDOWN_DRAIN_MS })`, a log line
    when `dropped` is not zero (`[cli] Shutdown: dropped <n>
    connection(s) still open after 1500 ms`), the leftover reap, then
    `exit(code)`. Clients get their WebSocket close frame, and an idle
    server exits at once instead of after a grace. The explicit exit
    stays, for three reasons. An idle loop is a promise about every
    handle, present and future: after the connections are gone, the
    `/logs` long-poll timers (up to 30 s), the query timers, a bundle
    child running through `output()` and the `sol check` pumps still
    hold the loop today. An engine that ends by itself kills its direct
    children only, not what they started. And a server is a host with a
    lifetime: it decides when it is done, as Vite does with
    `process.exit()` after `server.close()`. Rejected: going back to
    exit-by-idleness now that the close is bounded.
C2. **One deadline over the whole shutdown.** `SHUTDOWN_DEADLINE_MS`
    (4000) starts with `release`, on every path; when it fires the
    server logs `[cli] Shutdown did not finish within 4000 ms; ending
    now`, reaps and exits with 1. Inside it: `SHUTDOWN_DRAIN_MS` (1500),
    `SIMCTL_TERMINATE_TIMEOUT_MS` from 10000 to 2000, and
    `tunnel.close()` raced against `TUNNEL_CLOSE_TIMEOUT_MS` (1000).
    4000 stays under the 5 s Windows gives a console process after a
    close event.
C3. **The ack needs no timer.** The shutdown request is itself in
    flight, and a graceful close finishes a request in flight: the
    control case calls `finish` (not awaited) and returns the ack.
    `SHUTDOWN_ACK_MS` goes. `release` also wakes the `/logs` waiters, so
    a follower gets its answer instead of a cut connection.
C4. **Children: kill, list what was left, log it.** `release` kills the
    children the server holds a handle for (the local client, the
    startup `sol check`). Before the exit the server reads
    `descendants(pid)` of itself, kills each one still alive and logs
    `[cli] Shutdown: killed <n> leftover process(es): <pid> <name>,
    ...`. `descendants(pid: number): { pid: number; name: string }[]`
    is new in `flux:process` (approved), over `forge::process` and the
    `sysinfo` table that `kill` and `alive` use: every process whose
    parent chain leads to `pid`, parents first, the pid itself left out;
    a link counts only when the child started at or after its parent
    (Windows keeps a dead parent's pid, and pids are reused). The same
    code on the three desktop systems; on Windows, where no process
    group exists, it is the parent links of the process table and
    TerminateProcess per pid. Rejected: a process group per child on
    unix (Ctrl+C stops reaching the child, and a spawner that dies on a
    default signal leaves it alive); a Job Object on Windows (new FFI,
    an assignment at spawn, no unix twin); a tree option on
    `Child.kill()` (the bundle children have no handle).
C5. **Signals take the same path.** The server subscribes to SIGINT,
    SIGTERM and SIGHUP on unix and to SIGINT on Windows (the platform
    test replaces today's error line), and `release` keeps the
    listeners: a signal during a shutdown is a no-op, the deadline is
    running. With B a dropped listener would no longer swallow the
    signal, but the default action in the middle of a shutdown would
    skip the reap.
C6. **The launcher bounds its wait.** `launchServer` relays SIGINT,
    SIGTERM and SIGHUP to `flux` (nothing on Windows: Ctrl+C reaches
    every process of the console, and a relay there is a hard kill),
    then waits `LAUNCHER_EXIT_GRACE_MS` (`SHUTDOWN_DEADLINE_MS` + 2000).
    If `flux` is still up it kills the tree below itself
    (`lib/kill-tree.ts`: `taskkill /pid <pid> /T /F` on Windows, a
    `ps -A -o pid=,ppid=` walk and SIGKILL elsewhere, Playwright's two
    forms), prints `Dev server did not exit within 6000 ms of <signal>;
    killed it`, removes its temp script and exits with 1. Both bounds
    come from `src/lib/shutdown-bounds.ts`.
C7. **Exit codes.** 0 for an orderly shutdown (control API, repl
    `quit`, a signal), 1 when a deadline cut it, the given code on the
    two startup failures that call `shutdown()` today.

Files: `packages/cli/src/server/main.ts`, `server/control.ts` (hooks
`{ release, finish }`, the waiters), `packages/cli/src/main.ts`, new
`src/lib/kill-tree.ts` and `src/lib/shutdown-bounds.ts`,
`forge/src/process.rs` (`descendants`, with unit tests: a child and a
grandchild are found, a sibling and the pid itself are not),
`flux/src/forge_plugins/process.rs`,
`packages/flux-types/modules/process.d.ts`, `flux/tests/process.test.ts`,
`packages/cli/src/types/control.d.ts` (`ShutdownResponse`),
`packages/cli/agents/debugging.md`, `packages/cli/src/server/docs.md`,
and the "Stop" paragraph of the root `CLAUDE.md` (approved: our lines
only; main's copy carries the maintainer's own unstaged edit, so the
integration takes the lines, not the file).

Tests: `packages/cli/tests/dev-server-shutdown.test.ts`, a `flux:test`
file run by `sol test` on the `flux` binary. It starts the real command
(`bun packages/cli/bin/sol ...` through `flux:subprocess`) on a free
port, with `HOME` / `USERPROFILE` set to a temp folder so the machine's
registry is never touched, and a fixture entry of its own (a fixture
project for `--project`, so the key never meets a developer's server).
Before each stop it records the launcher's pid and
`descendants(launcher)`; after it, it polls `alive()` on every recorded
pid and expects none within `SHUTDOWN_DEADLINE_MS` plus the launcher
grace. A guard kills what is left and removes the temp folders on every
outcome.

Over the control API (every OS):

1. `sol server --file`, idle; the ack arrives (C3) and the exit is well
   under `SHUTDOWN_DRAIN_MS`.
2. `sol server --file --lan`, idle.
3. `sol server --file`, with a `/logs?wait=30000` long-poll and a
   request whose headers never finish (`flux:net`) in flight: the poll
   is answered, the log has the "dropped 1 connection(s)" line. This is
   the reproduction; it fails on today's code.
4. `sol server --file`, shut down while the startup `sol check` runs, so
   the recorded tree holds `bun` and `tsc`.
5. `sol run --project --lan` with the real dev client under
   `SDL_VIDEODRIVER=offscreen`: the client's pid is in the recorded
   tree. In its own file, `dev-server-run-shutdown.test.ts`. Without a
   staged dev client it prints that it did not run (`flux:test` has no
   skip); with `SOLIDRT_REQUIRE_DEV_CLIENT=1` a missing client fails.

By signal (unix; `kill -TERM <pid>` through `flux:subprocess`):

6. SIGTERM to the launcher, with the stalled request of case 3.
7. SIGTERM to the server pid of `live.json` (what CLAUDE.md tells an
   agent to signal), the same state.
8. `sol run --project`, SIGTERM to the launcher (in the run file).

`kill-tree.ts` gets a unit test on a small tree of `flux` children.
Prove each check can fail: run cases 3 and 6 on the unfixed code first
and record the failure here.

CI: `test-forge`, `test-flux`, `test-js` (linux, linux-arm, windows) and
the `macos` job run parts A and B and cases 1 to 4, 6 and 7 with no
workflow change; add ore's signal test to the job that runs ore's tests
(find it; add the step if ore has none). `test-app` (linux) builds the
dev client: add `make -C flux flux PROFILE=ci` there and one step that
runs `dev-server-run-shutdown.test.ts` by path with
`SOLIDRT_REQUIRE_DEV_CLIENT=1` and `SDL_VIDEODRIVER=offscreen`. Keep
each file under the harness's 120 s file timeout (measure a server
start on each runner first); split by mode if a runner needs it.

Lane notes: edit only in the lane's worktree (`../wt-dev-shutdown`
beside the checkout); run every cargo, make, git and `bun run sol` command
through its wrapper script (`../wt-dev-shutdown.sh`). A dev server started by hand
from the lane uses `--file` and port 34896, never `--project` (its key
would be the main checkout's). The tests are safe either way: their
registry is the temp `HOME`. Never `make test` or
`cargo test --workspace`.

### Second desktop OS

Windows 11, `ssh evelien` (WSL2; checkout `/mnt/d/dev/solidrt`, clean,
branch `own-renderer` at 271dde41, bun 1.4.3 against `.bun-version`
1.4.5, no release `flux.exe` built, 896 GB free). The Mac mini is in use
and is not touched; macOS is covered by the CI `macos` job only.

1. Keep the PC awake for the run: start one hidden PowerShell process
   that calls `SetThreadExecutionState(ES_CONTINUOUS |
   ES_SYSTEM_REQUIRED)` (0x80000001, through `Add-Type`) and then
   sleeps; note its pid. No power setting is changed.
2. Note `git rev-parse HEAD` and the branch there. Make a git bundle of
   `271dde41..lane/dev-shutdown` here, copy it over, and pull it into a
   new local branch in the Windows checkout.
3. Build with MSYS bash: `source /d/dev/env.sh && make -C flux flux`.
   Update bun to `.bun-version` first if `bun install` asks for it.
4. Run, each as a Windows process (`ssh -n ... Start-Process`, output to
   a log file): `cargo test -p forge --features http` filtered to the
   http and process tests, `cargo test -p ore` for the signal unit test,
   and `bun packages/cli/src/main.ts test` on
   `flux/tests/http.test.ts`, `flux/tests/process.test.ts` and
   `packages/cli/tests/dev-server-shutdown.test.ts` with `SOLIDRT_HOME`
   set.
5. By hand: confirm that bun's `proc.kill("SIGTERM")` is a hard kill
   there, that a server start logs no signal error, and that
   `kill-tree.ts` ends a running tree (start a server, call the helper
   on it).
6. Leave it clean: `tasklist` shows no `flux.exe`, `bun.exe` or
   `solidrt-go.exe` of the run, the keep-awake process is stopped and
   gone, the test branch, the bundle and the logs are deleted, the
   checkout is back on its branch and commit.

Not covered on Windows by a test: Ctrl+C. Two looks for the maintainer
at the PC's own console, collected at the end: Ctrl+C in a running
`sol server` ends all its processes and prints no kill line; and a flux
script that subscribes to SIGINT and unsubscribes ends on Ctrl+C. Also
not covered: a hard kill of the launcher, after which the server and
its client stay up (unix has the same hole for `kill -9`).

## Implementation (lane `lane/dev-shutdown`)

Parts A, B and C are on the lane, one commit each. What a review needs
beside the plan:

- **The reproduction.** `packages/cli/tests/dev-server-shutdown.test.ts`
  run against the unfixed dev server with the server on the pre-A `flux`
  (main's, through `SOLIDRT_HOME` for the launcher only; the harness on
  the new one for `descendants`): case 3 hit the 30 s test cap with the
  shutdown still in flight, case 6 failed with `Still alive after 10000
  ms` (the launcher and the server). On the unfixed dev server with the
  part-A `flux`, case 3 still failed (the long poll was cut, status 0) and
  the rest passed only because A's 10 s default close bound cut the stall.
  With C, the file passes in about 10 s (six cases), the `sol run` file in
  about 3 s (two cases, dev client offscreen).
- **B2, Windows, deviates.** tokio 1.54.1's console handler already answers
  an event only while a receiver of it is alive, and hands it to the next
  handler (the default, `STATUS_CONTROL_C_EXIT`) otherwise
  (`tokio/src/signal/windows/sys.rs`, `handler`: a `watch::Sender::send`
  that fails with no receiver returns FALSE). The old `SignalStream` made
  a new receiver per `recv`, so the contract broke the other way: a Ctrl+C
  between two deliveries, with a listener, ended the process. The stream
  now holds one `tokio::signal::windows::CtrlC` for its life; there is no
  console handler of ours and no `Win32_System_Console` feature. The
  Windows unit test checks the names (SIGINT opens, SIGTERM is refused);
  the count-to-answer decision is tokio's.
- **B1 uses signal-hook's safe API.** `signal_hook::flag::
  register_conditional_default` is the documented form of the planned
  action (an `AtomicBool` the handler reads, then
  `emulate_default_handler`); no `unsafe` of ours.
- **A2's bound is ours, from a head's first byte.** hyper's
  `header_read_timeout` starts when hyper starts to read a head (the
  connection's start, or the end of the previous response), so it also cut
  idle keep-alive connections, with a warning each, and made
  `keepAliveTimeoutMs: Infinity` no bound in fact (the review's finding).
  hyper's timer is off; `ProgressIo` notes the first byte read while the
  connection waits for a request, and `drive` drops a head not whole within
  the bound of it, with the `[flux] serve connection error` warning.
- **Pipelined heads: the keep-alive bound, decided 2026-12-22 (option A).**
  A head whose bytes come while the previous request is still in flight is
  bounded by `keepAliveTimeoutMs` once that response is queued (hyper holds
  the bytes unread, so the connection counts as idle), and with
  `keepAliveTimeoutMs: Infinity` only by the drain bound of `close()`.
  Browsers and most clients do not pipeline HTTP/1.1; the docs say so. A
  framing reader that followed every byte above hyper (`http_head.rs`,
  httparse) was tried and taken out: a request stops counting as in flight
  when hyper drops the response body, which is when its last frame is
  queued, not sent, and hyper reads the rest of a pipelined head only
  after the response is flushed, so the header bound cut a healthy
  pipelined connection in the middle of a large response (the second
  review: 128 390 of 16 777 216 bytes, then a reset). The forge test
  `a_large_response_to_a_pipelining_client_that_reads_late_is_delivered_whole`
  holds it. Rejected, option B: keep the reader and make "in flight" last
  until the response is flushed. It means a flush signal hyper does not
  give (a write-side counter beneath it, with TLS between), for a client
  behaviour browsers do not have.
- **A3's idle.** Idle is no request in flight and no byte of a next one; the
  keep-alive bound closes an idle connection gracefully, with no log line.
  The keep-alive wait arms one timer per idle period, not one per request.
- **A bound too long for a clock is no bound.** `forge::http::BOUND_MAX`
  (u32::MAX seconds, about 136 years): a longer bound (a close's drain, a
  connection bound) counts as `None`, as `Infinity` does in JS, and every
  deadline is a checked add. `close({ timeoutMs: 1e22 })` and
  `serve({ keepAliveTimeoutMs: 1e22, headersTimeoutMs: 1e22 })` panicked
  before (the review's finding).
- **`null` for a bound throws.** As flux's other options (`limit_option`):
  only undefined is absent. Options that are no object make `close` throw
  its own TypeError; undefined or null options are none given, as Web IDL
  takes an options dictionary.
- **The listener counts from `serve`.** `accept_loop` counts it when called,
  not at the loop's first poll, so a `close()` right after `serve` waits for
  it; flux calls it before the spawn.
- **`descendants` leaves threads out.** sysinfo lists a Linux process's
  threads as processes unless told not to (`without_tasks`); the first
  version listed the test's own threads and the kill took the test down.
  The forge test now starts a thread in its helper and expects it absent.
- **Release cost (A).** A loopback `fetch` against `serve` in one engine,
  20 000 sequential requests, release binaries, 10 alternating runs each:
  with hyper's header timer, main 56.3 us per request (median; 54.8 to
  58.0), the lane 58.5 us (56.9 to 60.0). With the header bound ours (no
  hyper timer per head), main 57.0 us (55.9 to 60.2), the lane 57.7 us
  (56.5 to 59.6): inside the run-to-run spread.
- **The stop is a module** (`packages/cli/src/server/stop.ts`): the order,
  the deadline, `stopTree` and the reap, tested on real processes with an
  injected exit (`tests/dev-server-stop.test.ts`). A real server never
  reaches the deadline or a leftover by itself: every child it holds a
  handle for is stopped as a tree at the release, so only an `output()`
  bundle can be left, and the bounded steps (simulator 1 s, drain 1.5 s,
  tunnel 0.5 s) fit the 4 s deadline. `stopTree` on the dev client also
  stops what the app started (C4); the docs say so.
- **The one observed `SIGTERM to the server` failure** (launcher exit 1)
  did not come back: the HOME of a test server is now unique per run in
  the OS's temp folder (it was `home-<test>` in the shared sandbox, so two
  runs could read each other's registry record), a `stopsWhole` failure
  carries the elapsed time and the server's output, and the stop's steps
  fit its deadline (they did not: 2 s + 1.5 s + 1 s against 4 s). 20 runs
  in a row of `dev-server-shutdown.test.ts`, 7 tests each, all passed,
  four of them under load from other sessions (up to 47 s a run).
- **The stop waits for the trees it killed.** On Windows a kill
  (TerminateProcess) returns before the process is torn down, so the reap
  right after met the local client still listed and killed and named it
  again (`[cli] Shutdown: killed 1 leftover process(es): <pid>
  solidrt-go.exe`, the Windows run). `stopTree` now returns what it
  killed, and the release waits for it to be gone (`CHILD_EXIT_WAIT_MS`,
  inside the deadline) before the reap. Every `stopsWhole` in the tests
  asserts that the output has no leftover line.
- **A binding typed `T | null` answers `null`.** rquickjs turns `None` into
  `undefined`, so `ignoredAtStart` gave `undefined` on Windows (the
  Windows run). `marshal::or_null` is applied at every binding whose
  `.d.ts` promises `null`: `homedir`, `execPath`, `ignoredAtStart`
  (flux:process), `getBoundingBox`, `getBoundingBoxViewport`,
  `getLayoutBox` (the render tree), `lodLevel`, `cullState`, `cellState`,
  `regionState` (spatial), and `find`, `node`, `outline`, `path` (the test
  host's gui, whose callers compare with `=== null`). The bindings that
  promise `undefined` (`readCurve`, `URLSearchParams` `at`, sqlite `get`,
  `ws.remoteAddress`) keep it.
- **A stop re-looks for what a killed process started.** The Windows run
  at `920601a6` saw `dev-server-shutdown.test.ts` hang at the 120 s file
  cap in 3 of 17 runs, right after the startup-typecheck case. Likely (not
  proven): the check's bun starts tsc in the moment it is killed; Windows
  keeps the dead parent's pid on tsc, so no walk from a live process
  reaches it, and tsc holds the launcher's output pipe, which kept the
  harness's reads open. `stopTree` lists the tree before any kill, kills
  it parents first (a killed parent starts nothing more; bottom-up would
  let a parent start a new child while its children die), then looks
  again for `TREE_STOP_MS` for the orphans of every process it killed,
  through `descendants(pid, startedAt)`, which follows a gone process's
  recorded children by its start. That is the Windows path. Unix hands
  such an orphan to init at once, out of every tree, so there the stop
  freezes first (open question 7): SIGSTOP on the child, then on what
  each listing finds, parents first, until a listing finds nothing new
  (bounded by `TREE_STOP_MS`), then SIGKILL on every frozen (pid,
  startedAt). A stopped process starts nothing more, so the moment in
  which a child leaves the tree at its parent's kill is narrowed, not
  closed: a fork already in the kernel when the SIGSTOP is queued
  completes first, and only a later listing finds its child. A stopTree
  whose child is no longer below the server kills the handle and lists
  nothing: the pid may be another process's by then. The reap freezes what it finds
  the same way. `dev-server-stop.test.ts` reproduces the window with a
  shell that starts a sleeper every 5 ms: a stop that lists, kills the
  parent and kills what it listed leaves sleepers under init, and
  `stopTree` leaves none (the test fails with the old unix stop). The
  step budget is `STOP_STEPS_MS` = 3750 ms against the 4000 ms
  `SHUTDOWN_DEADLINE_MS`: the tree stop (250), the wait for the trees to
  be gone (250), simctl (1000), the drain (1500), the tunnel (500) and
  the reap's freeze (250). The harness's reads of the launcher's output now end
  `PIPE_DRAIN_MS` after the launcher exits, so a held pipe cannot hang a
  test file; `dev-server-stop.test.ts` holds one with a shell's background
  sleeper (it timed out on the old read).
- **The launcher's grace** is tested end to end (unix): the server is
  stopped with SIGSTOP, SIGTERM goes to the launcher, which kills the tree
  after 6 s, says so and exits 1.

## Open questions

Every question is answered; nothing stays open.

1. **Where the `signal-hook` edge lands.** Decided with the plan's
   approval on 2026-12-21: ore. The answer on 2026-12-21
   named forge. CLAUDE.md's placement rule sends new per-platform code
   to ore, and the Windows half is Win32 code, so the plan puts the OS
   half in `ore::signal` and the edge on ore. Recommendation: ore. If
   forge is meant, B is the same code in `forge/src/process.rs` and
   nothing else changes.
2. **New public shapes in `flux:http`** (decisions A1 to A3), approved
   with the plan on 2026-12-21:
   `close(options?: { timeoutMs?: number }): Promise<{ dropped: number }>`,
   and the serve options `headersTimeoutMs` (30 s) and
   `keepAliveTimeoutMs` (10 s). `close` returned nothing before, and a
   closed server now drops its connections after 10 s by default.
   Recommendation: approve as written.
3. **Two looks at the Windows PC's console** for Ctrl+C (see the
   Windows run): taken by the maintainer on 2026-12-22, all passed (see
   Findings).
4. **A start time on `descendants` entries.** Decided 2026-12-22: entries
   are `{ pid, name, startedAt }`, `startedAt` in milliseconds since the
   epoch at the OS's precision (whole seconds). Prior art: psutil's
   `Process.children(recursive=True)`, `create_time()`, and `is_running()`,
   which compares the create time to detect a reused pid; Node, Deno and
   Bun have no such API (Node users parse `ps`/`wmic` through pidtree,
   ps-tree, tree-kill). Implemented: the harness's survivor check and the
   cleanups compare (pid, startedAt), and the dev server's `stopTree` and
   reap kill by (pid, startedAt). `descendants(pid, startedAt?)`, whose
   second argument follows a gone process's recorded children by its
   start (the Windows orphan look), approved as written on 2026-12-22.
5. **`alive(pid, startedAt?)` and `kill(pid, { startedAt?, signal? })`:
   decided (approved on 2026-12-22).** Comparing (pid, startedAt) for a
   remembered pid needs the start time of a pid now; an optional second
   argument says "this process, if it is still the one that started then"
   (psutil's `is_running()`), and `kill` checks the start in the same
   lookup as the kill (a window of microseconds remains between the two).
   Rejected: a separate `startedAt(pid)` reader (two calls, with a longer
   window between the read and the kill). The freeze (question 7) needs
   other signals than SIGKILL, so `kill` takes an options object,
   `kill(pid, { startedAt?, signal? })`, approved on 2026-12-22; `alive`
   stays positional. `signal` takes Node's names (SIGKILL, the default,
   SIGTERM, SIGINT, SIGHUP, SIGQUIT, SIGUSR1, SIGUSR2, SIGSTOP, SIGCONT).
   On Windows SIGKILL, SIGTERM and SIGINT each end the process
   (TerminateProcess, exit code 1), as Node does, and any other name is a
   TypeError; any bad option is a TypeError. The send is ore's
   (`ore::signal::send`, `Sendable`); forge's `kill` checks the start and
   sends in one lookup.
6. **`ignoredAtStart(signal): boolean | null` in flux:process: decided
   (approved on 2026-12-22).** The maintainer decided on 2026-12-22 to keep `nohup`
   working. The fact is ore's (`ore::signal::ignored_at_start`: the
   inherited disposition of every known signal, read once before ore
   installs anything; `null` on Windows, which cannot say), and the
   choice is the host's: the dev server reads it and does not subscribe to
   SIGHUP when it was ignored, and says so in its log. `on()` keeps
   meaning what it says (a listener catches the signal, as in Node).
   Rejected: `on()` on an inherited-ignored signal staying ignored, as a
   POSIX shell's `trap` does: a hidden policy inside a low-level call (the
   app would have to learn from a return value or a property why its
   listener never fires) and a break from Node's meaning of `on`. The
   launcher (bun) reads its own start the same way (Linux
   `/proc/self/status`, else `ps -o sigignore=`; `null` keeps the relay),
   installs no SIGHUP relay when ignored, and starts the server through a
   shell's `trap '' HUP`, because `Bun.spawn` starts a child with every
   signal at its default. Not verified here: macOS `ps -o sigignore=`
   (the macOS CI job runs the test).
7. **The unix window between the listing and a parent's kill: decided
   2026-12-22 (option A, freeze then kill).** See the Findings. Rejected:
   a subreaper (`PR_SET_CHILD_SUBREAPER` is Linux only; macOS has no
   such call).
