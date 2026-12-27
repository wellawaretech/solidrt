---
title: A project's own Android Player installs beside the stock one
description: "The Player APK that `sol android` derives for a project with a custom runtime gets the project's application id and label, but keeps the names that the build made from the old id, such as the authority of androidx's startup provider, so Android refuses to install it on a device that has the stock Player: rename them all, as the pack path does."
created: 2026-12-27
---

# A project's own Android Player installs beside the stock one

What it looks like: a project has a custom runtime, and the device already has
the stock dev Player. The install of the project's Player fails with
`INSTALL_FAILED_CONFLICTING_PROVIDER`. It works after the stock Player is
removed, and then the stock one cannot be installed. Two projects with a
custom runtime keep each other out in the same way.

The cause is in `swapLibs` (`packages/cli/src/pack/android/apk.ts`). It
replaces the package and the launcher label in the manifest, and no other
name. The manifest also holds names that the build derived from the
application id with `${applicationId}.<suffix>`: the authority of the startup
provider (`<id>.androidx-startup`) and the permission of the receivers that
androidx declares. Android allows one app for each provider authority and for
each declared permission.

The pack path has the answer. `patchManifest` in the same file gives the
manifest's names to `applicationIdRenames`
(`packages/cli/src/pack/android/app-id.ts`), which finds the id and every
name that starts with it.

## Done looks like

- The project's Player and the stock Player are installed on one device at the
  same time, and both start.
- The Players of two projects with a custom runtime are, too.
- `swapLibs` and `patchManifest` rename the id through the same function.
- A test derives a Player with an identity from a manifest that has a provider
  and a permission of the old id, and finds no name of the old id in it. It
  fails on the code of today.

## What it involves

Take the replacements of `swapLibs` from `applicationIdRenames`, and add the
version name and the label to them. The classes of the Player are in
`com.solidrt.app`, and its ids start with `com.solidrt.player`, so the rename
finds no class. Check that this stays so for a base that is itself derived.
