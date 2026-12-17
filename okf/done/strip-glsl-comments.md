---
title: Strip GLSL comments in production builds
description: A production build removes the comments from every shader tagged with SolidRT's glsl (imported from @solidrt) and from every .glsl/.vert/.frag text import, keeping every line where it was; a light obfuscation, since no real shader protection exists on GLES, and not a size measure.
created: 2026-12-15
completed: 2026-12-17
---

# Strip GLSL comments in production builds

## Problem

QuickJS bytecode stores string constants verbatim. Every shader in a packed
app shipped as written, comments included. The 2d and 3d shaders carry their
intent in comments, so anyone who dumped the strings from the bytecode read
the full reasoning of each shader. Bun's `--minify` does not touch string
contents.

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

So the goal is removing the comments, nothing more: not size, and not
renaming identifiers (a renamer needs the whole program to know which names
are safe, and our shaders are fragments joined at runtime).

## What was built

- `stripGlslComments(parts)` (`packages/cli/src/bundle/glsl-comments.ts`,
  tests in `packages/cli/tests/glsl-comments.test.ts`). It removes `//` and
  `/* */` comments and leaves everything else as written, whitespace
  included, so tokens never merge and the preprocessor needs no special
  case. A block comment becomes its line ends, or one space. Every line end
  (LF, CR or CRLF) stays, so a driver's compile error cites the same line in
  a packed app as in dev. It takes a template's
  pieces: a comment a `${}` hole falls inside is kept whole, since removing
  it would turn the hole's value into code.
- A Babel plugin (`glslComments` in `bundler.ts`) rewrites every template
  whose tag is SolidRT's `glsl`: imported from a `@solidrt/` module, by name,
  aliased or through a namespace. A `glsl` of any other origin (an app's own,
  another library's) is not ours to rewrite and keeps its comments.
- `inlineImport` strips `.glsl`, `.vert` and `.frag` text imports, the
  shader extensions `assets.d.ts` types as text.
- Dependencies skip Babel, so a `node_modules` `.js`/`.ts` file that names
  `@solidrt/` and `glsl`, or a shader file, takes a Babel pass that strips
  those comments and does nothing else: the 2d and 3d shaders in an app on
  the published packages, and any other package's shaders tagged with
  SolidRT's `glsl` or imported as text. The pass inlines the package's
  shader text imports itself, because Bun's plugin hooks cannot tell a text
  import from a bare one (no attributes in `onResolve` or `onLoad`).
- It runs in every production build (`sol pack`, `sol bundle`, `sol
  render`, and the flux bundles: the background entry, `--flux`), never
  with `--dev`: the same switch that drops sourcemaps.
- 3d's two local `glsl = String.raw` aliases became imports, so the rule
  covers them: `glsl.ts` imports from the new GPU-free export
  `@solidrt/core/shaders` (it stays runnable on bare flux), `splat.ts` from
  `@solidrt/core/gpu`. Core's own `shaders.ts` defines the tag; its one
  template must stay comment-free.

## Rejected

- Heuristic detection of untagged shaders (strings that look like GLSL),
  for stripping or for a warning: the tag and the shader file extensions are
  the only ways a shader is known.
- Shader Minifier, glslang/SPIRV-Cross and the small npm minifiers: they
  rename or compact, need complete shaders, or fail the dependency rule.
- Shader files read from `assets/` at runtime ship byte for byte. Stripping
  them belongs to processing the assets folder as a whole, noted in
  [asset-build-stage](../backlog/asset-build-stage.md).

## Verified

A packed 3d example carried none of the 101 GLSL comment texts its dev pack
carries. Production and dev renders of a 3d and two 2d examples were
byte-identical, frame for frame.
