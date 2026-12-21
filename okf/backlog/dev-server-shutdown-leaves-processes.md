---
title: A dev server acks a shutdown but its processes stay up
description: POST /__control__/shutdown answers {ok:true} and closes the listeners, but a process of the server stays up (seen with sol server --file --lan and with sol run) and in one run ignored SIGTERM, so a caller must kill it by pid; the server must exit after the ack.
created: 2026-12-21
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

## Involves

- `packages/cli/src/server/control.ts`: the `/__control__/shutdown` case,
  `shutdownHooks.release` and `closeListeners`.
- Find what keeps the process alive after `closeListeners`: a child
  process, a socket, a timer, a watch, or a signal handler that swallows
  SIGTERM. Check whether the `--lan` and `server` paths install their
  shutdown hooks the same way `run` does.
