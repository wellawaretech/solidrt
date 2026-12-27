---
title: Secure storage for small secrets
description: An app that stays signed in can keep its token only in a file (flux:fs with private true at best), because nothing reaches the platform's secret store; a small per-app string store over Keychain, Android Keystore, DPAPI or Credential Manager and the Secret Service, in ore with a flux module over it, closes that.
created: 2026-12-27
---

# Secure storage for small secrets

## Problem

An app signs in to a server once and stays signed in. It has to keep a
credential across restarts: a bearer token, a refresh token, a private key
exported as JWK. Every platform has a store for these, and no app can reach
it. What there is today:

- `flux:fs` with `private: true` (`ore/src/file_private.rs`): a file only its
  user reads. The bytes are plain, so they are in a backup and in a copy of
  the folder, and any program that runs as the user reads them.
- `flux:sqlite`: the same plain bytes in the app's storage folder.

Named before as missing: item 10 of the "Missing" list in
[the ore review](../review/ore.md), [web-crypto](../done/web-crypto.md) and
[flux-ssh](../done/flux-ssh.md), both of which left it to an item of its own.

## Done looks like

- An app sets, gets and deletes a string under a name. The value is still
  there after a restart.
- The store is the platform's own, and what it protects against is documented
  per platform. On each one the value is encrypted on the disk, so a copied
  folder or a stolen disk does not give it away. Other programs differ:

  | Platform | Store | Another program of the same user |
  |---|---|---|
  | iOS | Keychain | cannot read it |
  | Android | a Keystore key, which never leaves the system, encrypts a file of the app | cannot read it |
  | macOS | Keychain | the system asks the user first |
  | Windows | DPAPI or Credential Manager | can read it |
  | Linux | Secret Service (GNOME Keyring, KWallet), over D-Bus | can read it while the store is unlocked |

- An item belongs to the app's id: an app does not find another app's items
  by accident, also where the platform does not enforce it.
- Where there is no store (a Linux box without a Secret Service, a locked
  one), the call rejects with an error that says so, and the app can ask
  before it calls. The runtime never falls back to a file on its own: the
  app decides that.
- A value has a named size limit, the same on every platform.
- Tests that need no real store, and one run against the real store on each
  target that is built.

## Involved

- The facility is ore's (the placement questions in CLAUDE.md: it reaches the
  OS), with a thin module in flux `ore_plugins/` over it. JNI on Android,
  no activity needed.
- Prior art for the shape: `expo-secure-store`, `react-native-keychain`,
  Electron's `safeStorage`.
- zbus is in ore already, for the portals. A client for the Secret Service
  over it is our own code or a new crate: to decide in the plan, by the
  dependency rules.

## Open questions

- The module's name and shape.
- Windows: Credential Manager has a small limit per item, DPAPI encrypts a
  file we keep. The size limit follows from this choice.
- Whether a backup or a move to a new device carries the items (the Keychain
  and Android differ), and which knob the app gets.
- An item that needs the user's presence (biometrics) to read: not in the
  first version. The shape must leave room for it.
