---
title: sol bundle and sol assets get some output options wrong
description: sol bundle --compile fails on its own earlier output, --flux ignores --json, --stdout with a prebuilt bundle writes a file, and sol assets --json --output prints a line after the JSON.
created: 2026-12-26
---

# sol bundle and sol assets get some output options wrong

Four faults in the output options, all found by running the commands:

| Command | What happens |
|---|---|
| `sol bundle --compile`, a second time | fails with "exists and is not a bundle output": `ensureOutDir` (`packages/cli/src/bundle/main.ts`) does not count a `.fluxbc` file as output of its own |
| `sol bundle --flux --json` | ignores `--json` and writes files |
| `sol bundle --stdout app.sol.js` | ignores `--stdout` and writes a file |
| `sol assets --json --output <dir>` | prints a `>> wrote` line on stdout after the JSON object |

An option that a form of the command does not support is refused in
`validateArgs`, as the other conflicts are, or it works.

Done looks like: each row is fixed, with a test in `packages/cli/tests/`.
