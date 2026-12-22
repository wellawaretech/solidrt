---
title: sol pack --apk refuses the default app id of a package named like 3d
description: A project without solidrt.appId gets an app id derived from its package name, and for a name such as "3d" that id is not a valid Android application id, so `sol pack --apk` fails with no CLI or env override; the default must be valid on every target, or the pack must say plainly that an appId is required.
created: 2026-12-22
---

# sol pack --apk refuses the default app id of a package named like 3d

## Symptom

Seen 2026-12-22 packing `packages/3d/examples/model.tsx` for an Android
device: with no `solidrt.appId`, the pack derives the app id `"3d"` from
the package name, and Android refuses it as an application id (each
segment must start with a letter, and at least two segments are needed).
No command-line flag or environment variable overrides it, so the only
way through was a temporary `"solidrt": { "appId": ... }` in
`package.json`. The CLI's own guidance calls an unset appId "a warning
only", which is not true for `--apk`.

## Work

- Decide the rule for the default app id so it is valid on every target
  (Android application id, iOS bundle id, desktop): derive a valid id, or
  refuse an unset appId for a store-bound target with a message that names
  the key and an example.
- Prior art: what Expo, Capacitor and Tauri do when the id is unset.
- Make the docs and the warning true.

## Done looks like

`sol pack --apk` of a project with no appId either produces a valid id or
fails with one sentence naming `solidrt.appId`; a test covers a package
name that is not a valid id segment.
