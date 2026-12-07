---
title: Develop the background entry under sol run
description: "The windowless run mode (okf/plans/windowless-run-mode.md) left the developer loop out by decision (its D6 and D7): sol run does not serve the background entry, so a wake under the dev client only notifies the window, and the dev Player has no windowless host, so a broadcast into it logs and ends. Editing background.ts and seeing it run live needs both: the dev server watching, bundling and pushing the background entry into the running client's second engine, and the Player starting windowless for a named installed app."
created: 2026-12-07
---

# Develop the background entry under sol run

Follow-up of okf/plans/windowless-run-mode.md. That item made the
background entry (`solidrt.background`) run in its own engine on every
wake, for a packed app on Android and desktop. It chose to leave the
developer loop for later (decisions D6 and D7 there). This is that loop.

## What is missing

- **The dev server does not serve the background entry.** `sol run`
  bundles and pushes the main entry and the `"use isolate"` modules, not
  `solidrt.background`. Under the dev client a `wake` (the control API's
  `/__control__/wake`, the MCP `send_wake`, `sol:test`'s `wake()`) answers
  `background: false` and only notifies the window; the second engine
  never runs. The interim is a pack folder: `sol pack` and a client
  started with `--assets <folder>` run the entry beside the window, and
  `sol bundle --flux src/background.ts` plus `solidrt --windowless` run it
  alone.
- **The dev Player has no windowless host.** A broadcast into
  `com.solidrt.player.dev` logs "the player has no windowless host" and
  ends with code 2. The Player hosts whichever app a dev server pushes, so
  a cold wake has no app to run: nothing says which installed app's
  background entry is meant.

## What it involves

- **The dev push carries the background entry.** The server watches the
  file, bundles it the way it bundles an isolate (`bundleFlux`, `sol:*`
  external), and sends it with the app's assets so the client registers
  it with `wake::set_gui_background` (the pack-folder path already does
  this from the manifest; the dev path reuses it). A change to the file
  re-registers the entry; a run in flight finishes on the old one.
- **The Player runs windowless for a named app.** The broadcast names the
  installed app (an extra such as `sol_app`, the dev-app id the Player
  anchors storage under, `files/apps/<id>/`), and the Player's entry
  resolves that app's last pushed background bundle from its storage and
  runs the windowless host on it. Without the extra, or for an app with no
  pushed entry, it logs and ends as today.
- **The agents' loop.** `packages/cli/agents/debugging.md` states how to
  verify a background entry: `send_wake`, then `settle`, then the logs and
  the window's tree; `sol test`'s `wake()` runs the entry in the test host.

## Done looks like

- Editing `src/background.ts` under `sol run` and sending a wake runs the
  new code in the second engine, on desktop and on the Player, with the
  log and the window's notification both visible through the control API.
- `am broadcast` into the force-stopped Player with the app named runs
  that app's background entry with no window.
- The pack-folder workaround is no longer needed for development and the
  debugging guide says so.
