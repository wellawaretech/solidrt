---
title: Minify GLSL in packed bundles
description: A pack-only build pass that strips comments and whitespace from glsl-tagged shaders, for size and as light obfuscation; why no stock tool and no real shader protection exists.
created: 2026-12-15
---

# Minify GLSL in packed bundles

## Problem

QuickJS bytecode stores string constants verbatim (Latin-1, or UTF-16 when a
character needs it). Every shader in a packed app therefore ships as written:
comments, indentation and blank lines included. The 2d and 3d shaders are
heavily commented, so this costs bytes and hands the full intent of each
shader to anyone who dumps the strings from the bytecode. Bun's `--minify`
(off by default) does not touch string contents.

## What is possible, and what is not

Real protection of shader source is not possible on our stack. OpenGL ES (and
so ANGLE) accepts shaders only as GLSL text through `glShaderSource`; SPIR-V
ingestion exists in desktop GL 4.6 and Vulkan, not in GLES. `glProgramBinary`
is per GPU and driver version, a cache filled on the device, not a shipping
format. The plain GLSL always reaches the driver at runtime, where RenderDoc,
apitrace or an `LD_PRELOAD` hook on `glShaderSource` capture it more easily
than a bytecode dump does. Encrypting the strings is pointless: the key ships
in the same binary. The same holds for the JS itself, since QuickJS bytecode
decompiles to something readable.

What is realistic is obfuscation, at two depths:

- Strip comments and whitespace. Removes most of the intent (our shaders
  carry it in comments) and most of the bytes, for little code.
- Rename identifiers (locals and functions to short names). Must keep every
  name the outside reads: uniforms and attributes (looked up by name from
  JS), varyings (must match across stages), and the `Sprite` struct contract
  custom materials are written against. Needs a real GLSL front end.

## Existing tools

None fits as is (from a survey from memory; maintenance status unchecked):

- Shader Minifier (Ctrl-Alt-Test): the most mature, years of demoscene use,
  renames with options to preserve external names. A .NET tool; works on
  complete shader files.
- glslang to SPIR-V, spirv-opt, SPIRV-Cross back to GLSL ES: industrial
  Khronos tooling, output unrecognizable from the source. A heavy native
  toolchain inside `sol pack`; needs complete shaders.
- npm: `webpack-glsl-minify`, `glsl-minifier` (stackgl tokenizer), `glslx`:
  small, single-author, mostly dormant, so they fail the dependency rule.
  vite-plugin-glsl's `compress` only strips comments and whitespace.

The deciding constraint: most of our shaders are not complete at build time.
They are `glsl` fragments with `${...}` holes joined at runtime
(`SPRITE_VARYINGS`, the per-layer generated fragment in
`packages/2d/src/glsl.ts`, app materials). A renamer needs the whole program
to know which names are safe; we only have it at runtime, on the device.

## Proposal

Write our own stripper; leave renaming out.

- `minifyGlsl(src)`: a small tokenizer (comments, preprocessor lines, line
  continuations, whitespace), well under 100 lines. Removes `//` and `/* */`
  comments, collapses whitespace, drops blank lines, keeps a newline after
  every preprocessor line (`#version`, `#define`, `#ifdef` must stand on
  their own line), keeps `\`-newline continuations as written. Works on
  fragments.
- A Babel plugin in the existing `babelLoad` chain
  (`packages/cli/src/bundle/bundler.ts`) that rewrites each tagged template
  whose tag is the `glsl` binding from `@solidrt/core` (or a re-export from
  `@solidrt/2d` / `@solidrt/3d`; `glsl` is `String.raw`, see
  `packages/core/src/shaders.ts`). It minifies the quasis only, writes
  `raw` and `cooked`, and keeps one space at each `${}` edge so tokens do
  not merge across a hole.
- `.glsl`-style files inlined through `with { type: "text" }` run through the
  same `minifyGlsl` in `inlineImport`.
- Pack only (or `--minify`), never dev: driver compile errors cite GLSL line
  numbers, which must match the source while developing.

## Catches

- `node_modules` skips the Babel path (`solidPlugin`, `inlinePlugin`). In an
  app on the published packages, the 2d/3d shaders are exactly the ones the
  pass would miss. They need their own cheap `onLoad` path, entered only when
  the file text contains `` glsl` ``.
- Untagged shaders (plain strings) are not found. Either tag them or accept
  it.

## Done when

- A packed example with 2d or 3d shaders carries no GLSL comments or
  indentation in its bytecode, including the shaders from the packages.
- The shaders compile and the example renders the same as unpacked.
- Dev builds keep the source as written.
- First step: measure how many GLSL bytes a packed example carries now, to
  size the gain.
