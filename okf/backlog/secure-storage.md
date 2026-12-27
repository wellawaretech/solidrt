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

Size: medium, about that of `flux:notify`. Expected: 1,000 to 1,400 lines in
ore, about 200 in the flux plugin and about 500 of tests, plus the `.d.ts`,
the docs and the scaffold notes. No crate is needed that the lock file does
not hold.

The facility is ore's (the placement questions in CLAUDE.md: it reaches the
OS), with a thin module in flux `ore_plugins/` over it. Prior art for the
shape: `expo-secure-store`, `react-native-keychain`, Electron's `safeStorage`.

There are two kinds of backend. On macOS, iOS and Linux the system keeps the
items. On Android and Windows the system keeps the key, and ore keeps an
encrypted file: one file format and one set of file rules for both.

| Part | Size | What is there |
|---|---|---|
| Android | small to medium | The JNI glue (`ore/src/android.rs`, `SolidRTContext.java`), on the application context: no activity needed. The Keystore key and AES-GCM are the platform's own Java API. |
| Windows | small | `windows-sys` is ore's already; DPAPI (`CryptProtectData`) is one more feature of it. `file_private` and `file_replace` write the file. |
| macOS, iOS | small code, the most risk (below) | `security-framework` 3.7.0 is in both graphs, through `rustls-platform-verifier`. |
| Linux | medium | zbus is in ore, for the portals. The Secret Service client over it (session, unlock prompt, search, create, delete) is about 300 lines of our own; a ready-made client is a new crate. |
| Module, app id, size limit, a fake store for the tests | small to medium | The plugin pattern. The app id is lattice's (`lattice/src/storage.rs`) and has to reach the store. |

## Risks

- **macOS, the signature.** The Keychain ties an item to the code signature
  of the program that made it. A packed app fails strict validation today
  ([packed-exe-signable-container](packed-exe-signable-container.md)), and
  an ad-hoc signature changes with each build. Expected, not checked: the
  system asks the user again after each update of the app, or refuses. A
  probe in the plan step decides it: a packed app sets a value, is packed
  again with a change, and reads it. The signable container may have to
  land first.
- **macOS, the test machine.** A Mac that is reached only over ssh has nobody
  to answer a Keychain prompt, and its login keychain can be locked in such a
  session. The run against the real store needs a way around both.
- **iOS, the entitlement.** The Keychain wants an entitlement that comes with
  the signing. Whether the simulator build works without one is to be
  checked. A device waits for stage 2 of the pack
  ([ios-target](ios-target.md)).
- **The dev player** runs many apps under one identity of the system. There
  only our own naming by app id keeps their items apart.

## Open questions

Each with the recommendation so far; the plan decides.

- The module's name and shape: `flux:secrets`, with async `get`, `set` and
  `delete`, and an availability the app can read before it calls.
- Windows: DPAPI with a file we keep. Credential Manager takes at most 2,560
  bytes per item (`CRED_MAX_CREDENTIAL_BLOB_SIZE`), which is tight for a
  token or a JWK.
- The size limit: 64 KiB per value, to be checked against each store.
- Whether a backup or a move to a new device carries the items (the Keychain
  and Android differ), and which knob the app gets: by default the items stay
  on the device. On Android the encrypted file goes outside `data/`, the one
  folder that `backup: true` covers: the key never leaves the old device, so
  a restored file could not be read.
- An item that needs the user's presence (biometrics) to read: not in the
  first version. An options argument on the calls leaves room for it.
