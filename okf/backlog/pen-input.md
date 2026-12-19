---
title: Pen input - one pointer sequence, of type pen, with pressure and tilt
description: SDL's pen-to-mouse and pen-to-touch synthesis is left on and ore has no pen arm, so a stylus contact arrives twice, as a mouse and as a touch, and PointerType::Pen is never produced; turn the synthesis off, translate SDL's pen events, and carry pressure, tilt and hover in the event vocabulary.
created: 2026-12-19
---

# Pen input - one pointer sequence, of type pen, with pressure and tilt

From the ore review of 2026-12-10 ([okf/review/ore.md](../review/ore.md),
defect 1 and Missing 4); spot-checked on 2026-12-19.

## Symptom

`Platform::init` turns off SDL's touch-to-mouse and mouse-to-touch
synthesis but not `SDL_PEN_MOUSE_EVENTS` and `SDL_PEN_TOUCH_EVENTS`, which
are on by default (`ore/src/platform.rs`). The translation has no pen arm
(`ore/src/platform/translate.rs`). A pen contact on Windows, Linux or
Android therefore arrives as a `PointerDown` of type `Mouse` with pointer
id `SDL_PEN_MOUSEID`, and again as a `PointerDown` of type `Touch`.
`PointerType::Pen` (`ore/src/input.rs`) is never produced. A stylus tap
fires two pointer sequences, a drag draws two strokes, and a hovering pen
moves the "mouse". For a drawing or note-taking app this is a high
defect.

## Done looks like

- Both pen synthesis hints are off, and SDL's pen events translate to one
  pointer sequence of type `Pen`: down, move, up, and hover moves with no
  button.
- The event carries pressure, tilt and the eraser and barrel buttons where
  the platform reports them, as the Pointer Events standard names them
  (`pressure`, `tiltX`, `tiltY`, `pointerType: "pen"`).
- core's pointer events and gesture recognizers take the pen like the
  other pointer types, with the same pointer-capture rules.
- Tests: translation of a pen sequence (with the `WindowFacts` seam from
  [style-and-ci-baseline](style-and-ci-baseline.md)), and an app test that
  sees one sequence per contact.
- A read on a device with a stylus: the tablet, if it has one, or a
  Windows touch laptop.

## Involves

- Prior art: the W3C Pointer Events standard (the event shape), and
  SDL 3's pen API (`SDL_EVENT_PEN_*`).
