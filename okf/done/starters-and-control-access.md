---
title: Starters that work as documented, and a control API for this machine only
description: The sol init starters fit a phone, come to rest, take a tap and (router) navigate, with a test per starter in CI; --with picks the extensions without a terminal; the dev server's control API answers its own machine only, --lan or not, unless --lan-control opens it.
tags: [cli, init, scaffold, dev-server, security, ci]
created: 2026-12-27
---

# Starters that work as documented, and a control API for this machine only

## What was wrong

- The starters used fixed sizes, against core's own rule: the title was cut
  off on a phone in landscape.
- The logo looped, so the app never came to rest. `sol render --settle
  --strict`, the headless check AGENTS.md gives an agent, failed on every new
  project.
- README step 3 gave `pack --apk` before it said to set `appId`, and an APK
  refuses the default id.
- `sol init` without a terminal could only make a core app.
- The `dev` script starts the server with `--lan`, and `/__control__/` had no
  check: any device on the network could send input, read the clipboard text
  and stop the server.

Nothing in CI ran a starter, so none of it showed.

## Decisions

- **The gate is in the server, not in the `dev` script.** The script keeps
  `--lan`: a phone that connects is the point of it. A client fetches the app
  and holds a socket; it makes no control call.
- **"This machine" is the loopback and every address of its own interfaces.**
  The registry records the LAN address with `--lan`, and the console dials
  that one. The interfaces are read per request, because they change while
  the server runs.
- **`--lan-control` opens it to the network**, and the banner says so. This
  replaces the open remote access that okf/done/inspector.md called a designed
  feature. The console's Connect shows the refusal, which names the flag.
- **A tunnel peer is refused, also with `--lan-control`.** Its ticket is given
  to run the app. No tool drives a server through the tunnel.
- **`adb reverse` for `sol android` instead of `--lan` was rejected**: it was
  removed before because it does not work over wireless adb.
- **The starters size from `windowSize()`, not `designSize`**: a starter
  teaches the default way, and `designSize` is the exception for content of a
  fixed aspect.

## Tests

- `packages/cli/tests/starters.test.ts` writes each starter as init does and
  runs `sol check`, its tests, a layout test at a small phone's two
  orientations, and the headless render check. It also holds the basics guide
  to the default starter.
- `packages/cli/tests/control-access.test.ts` holds the rule, and a real
  server that refuses a tunnel peer.
- `packages/cli/tests/init-extensions.test.ts` holds `--with` and the
  AGENTS.md markers.

## Known limit

A page in a browser on this machine can send a request to the loopback, so the
gate does not stop it.
