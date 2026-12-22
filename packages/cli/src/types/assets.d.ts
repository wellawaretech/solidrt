// What the asset stage (src/stage/, a flux program) hands the bun flows
// (`sol assets --json`: pack, render, test) and the control API
// (`/__control__/assets`), and what its bun half (`sol assets --prepare`,
// src/assets/prepare.ts) hands it back. Type-only, shared by the bun side
// and the flux side (see bundle.d.ts on this folder).

import type { ConvertRequest } from "@solidrt/core/convert"

/** Which flows a conversion is for: the tool contract's `profile`. */
export type Profile = ConvertRequest["profile"]

/** One file of the built assets tree: its path in the app, the file that
 * holds its bytes (the source, or the converted file in the stage's cache)
 * and that file's hash and size, the manifest's entry. */
export type BuiltAsset = { path: string; file: string; sha256: string; size: number }

/** `sol assets --json` on stdout. */
export type AssetsOutput = { assets: BuiltAsset[] }

/**
 * What a file under assets/ ships as:
 * - "plain": no tool converts it; it ships as it is;
 * - "consumed": a conversion took it into its output; it does not ship;
 * - "fresh": converted, and the result matches the source, the tool, the
 *   options, the settings and every input it read;
 * - "stale": converted earlier, but one of those changed;
 * - "missing": never converted;
 * - "converting": a conversion runs now;
 * - "failed": the last conversion failed; `error` says why;
 * - "unsettled": a file the conversion depends on kept changing while it
 *   ran, run after run, or it went stale again after each conversion of
 *   a loop (tools that write each other's sources); `error` names it.
 * A "failed" or "unsettled" source converts again on its own once its
 * source, its tool, its options or settings, or a file it may have read
 * changes after its last run; an explicit reload and `sol assets` convert
 * it again whatever changed.
 * A "failed" or "unsettled" source keeps its earlier result in dev, when
 * it has one (`file`).
 */
export type AssetState = "plain" | "consumed" | "fresh" | "stale" | "missing" | "converting" | "failed" | "unsettled"

/** One file under assets/ as the stage planned it. */
export type PlannedAsset = {
  /** The file, as its path from the project root ("assets/car.glb"). */
  path: string
  state: AssetState
  /** The tool bound to it ("3d/model"), or null. */
  tool: string | null
  /** The format the tool writes ("sol3m"), or null. */
  writes: string | null
  /** The source whose conversion consumed this file, for "consumed". */
  consumedBy: string | null
  /** The file that ships under `path` (the source, or the converted file;
   * an earlier result while a new one is "stale" or "converting"), or
   * null when there is none. */
  file: string | null
  /** Of `file`. */
  sha256: string | null
  size: number | null
  /** The tool's message (its stderr) for "failed"; the files that kept
   * changing, or the loop it went stale in, for "unsettled". */
  error: string | null
}

/** `GET /__control__/assets`: every file under assets/, `file` left out. */
export type AssetsResponse = { assets: Omit<PlannedAsset, "file">[] }

/** One tool `sol assets --prepare` bundled for the stage: `script` the
 * written bundle, `sha256` its hash (the tool's identity in a conversion's
 * key), `inputs` the files it was built from, absolute. */
export type PreparedTool = { name: string; host: "bun" | "flux"; script: string; sha256: string; inputs: string[] }
