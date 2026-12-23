---
title: anvil checks its own shaders - shared constants generated into the GLSL, and a compile of every program in the crate's tests
description: The constants anvil's Rust and GLSL share are kept equal by comment (only BLUR_TAPS_MAX is formatted in), and the crate's tests are pure, so a GLSL typo or a drifted constant shows first in alloy's tests or at the first Renderer::new on a device.
created: 2026-12-23
---

# anvil checks its own shaders - shared constants generated into the GLSL, and a compile of every program in the crate's tests

From the anvil review of 2026-12-10 in [okf/review/](../review/anvil.md):
"Layering and style" (the constant twins, and the tests paragraph) and
recommendation 9. Filed by the triage of 2026-12-23; no item covered it.

## Findings

1. **Constant twins by comment.** `KIND_*`, `CAP_*`, `TILE_*`, `BLEND_*`,
   `ROUNDED_QUAD_PAD` and `SHADOW_REACH` exist once in Rust and once as
   literals in the GLSL in `anvil/src/renderer/exec.rs`. Only
   `BLUR_TAPS_MAX` is formatted into its shader. A change on one side
   draws wrong with no error.
2. **No compile check in the crate.** anvil's tests need no context, by
   design, and the GL-backed pixel tests live in alloy. So anvil alone
   cannot say that its thirteen programs compile.

## What it involves

- Format every shared constant into the GLSL from the Rust `const`, as
  `BLUR_TAPS_MAX` is. One place states each value.
- A GL test that builds a `Renderer` on a headless context and links every
  program, and one draw per instance kind. It can live in alloy's GL test
  set, which has the context (anvil depends on glow and euclid, not on a
  window); what matters is that it names every program, so a new one
  without a line fails.
- A pure test in anvil that the generated source holds no literal twin of
  a shared constant.

## Done looks like

- No value shared by Rust and GLSL is written twice.
- A typo in any of anvil's shaders fails a test that names the program.
- The test runs in CI on the headless context.
