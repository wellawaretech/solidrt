---
title: The macOS client crashes at startup in its headless test mode
description: On an M1 Mac mini (macOS 27, ANGLE over Metal) the debug client's headless test mode ends with SIGSEGV right after "GPU ready", so no app test runs on macOS; it worked on 2026-12-15 and the native code of main at a1b3d03e has the crash.
created: 2026-12-22
---

# The macOS client crashes at startup in its headless test mode

## Symptom

On the Mac mini (M1, macOS 27, ssh only, no window server for this
account), `bun run sol test <file> --only app` ends every file with "The
test host ended before the file had loaded". Run by hand,
`solidrt-go --test ... test.sol.js` exits with 139 (SIGSEGV), prints
nothing on stdout, and its log ends at:

```
[ore] video driver: offscreen
[ore] offscreen video driver needs EGL device enumeration, which this GL stack (ANGLE) does not provide; using a headless EGL context
[alloy] headless EGL 1.5 pbuffer context (1280x720)
[alloy] GPU ready: ... ANGLE Metal Renderer: Apple M1 ... (ANGLE 2.1.1 git hash: 71dd013cb359)
[alloy] anisotropic filtering up to 16x (EXT_texture_filter_anisotropic)
```

Seen on 2026-12-22 with a debug client built from origin/main a1b3d03e
(`make client PROFILE=debug`), on `packages/core/tests/availability.test.tsx`
and on a fixture app test. The same headless app path worked on the same
machine on 2026-12-15, so a native change between those dates is the
likely cause.

## Work

- Get a backtrace: lldb cannot attach over ssh and no crash report is
  written, so use a SIGSEGV handler dylib through
  `DYLD_INSERT_LIBRARIES` (the client is not hardened).
- Bisect the native changes between 2026-12-15 and a1b3d03e if the
  backtrace does not name the cause.
- Read `okf/notes/gpu-driver-faults.md` first; an ANGLE-on-Metal fault
  gets an entry there.

## Done looks like

`bun run sol test <app test> --only app` passes headless on the Mac
mini; a test or CI job that runs an app test on macOS catches it next
time (CI's macOS job, if it runs app tests, should have failed: find out
why it did not).
