import {
  chmodSync,
  cpSync,
  existsSync,
  mkdirSync,
  readdirSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs"
import { dirname, join, resolve } from "node:path"
import { collectAssets, loadAppIdentity, manifestDeclarations, manifestWindowSize, RUNTIME_VERSION, SOLIDRT_VERSION, type ManifestFont } from "../lib/project"
import type { BuiltAsset } from "../types/assets"
import type { Mode } from "../lib/mode"
import { runnerGlLibs } from "../lib/artifacts"
import { fail } from "../lib/fail"
import { isolateAssetPath } from "../bundle/bundler"

// The canonical flat pack folder (okf/plans/client-storage-updates.md, Pack
// output): runner + manifest.json + bundle.fluxbc + assets/. The manifest
// enumerates exactly the files belonging to the version - the runner is
// deliberately unlisted - and, unlike dev manifests, carries the full app
// identity (org, displayName). Fonts are the dev manifest's: the files the
// app binds in `solidrt.fonts` and its dropped aliases, which the runner
// layers over the fonts its program carries (lattice::Fonts); the defaults
// live in the runtime, so a default app packs no font file at all.

// The background entry's file in the pack (the manifest's `background`).
const BACKGROUND_FILE = "background.fluxbc"

function hashHex(bytes: Uint8Array): string {
  return new Bun.CryptoHasher("sha256").update(bytes).digest("hex")
}

export type PackFolder = {
  /** The canonical manifest JSON string (serialized once, written verbatim). */
  manifest: string
  /** Files to place in the folder: absolute source -> folder-relative path. */
  copies: Array<{ from: string; to: string }>
  /** Build outputs to place in the folder (isolate bytecode): folder-relative path + bytes. */
  files: Array<{ to: string; bytes: Buffer }>
  /** The font annotations the manifest carries, for the pack report. */
  fonts: ManifestFont[]
}

// `built` is the assets/ tree as the asset stage built it (lib/assets.ts):
// each file is copied from where the stage keeps it, the source or its
// converted form, under the path the app names. `isolates` are the app's
// isolate bundles compiled to bytecode; they ship as
// the manifest assets isolates/<id>.fluxbc (the production runtime has no
// compiler, so pack never ships isolate source). `background` is the
// project's background entry compiled to bytecode, or null when it declares
// none: a bundle like bundle.fluxbc (background.fluxbc, the manifest's
// `background`), not an asset.
export function buildPackFolder(
  mode: Mode,
  bytecode: Buffer,
  isolates: { id: string; bytecode: Buffer }[],
  background: Buffer | null,
  built: BuiltAsset[],
): PackFolder {
  let identity = loadAppIdentity(mode.entry, mode.projectDir)
  let { assets, fonts, icon } = collectAssets(mode.projectDir, built)
  let copies = built.map((a) => ({ from: a.file, to: a.path }))
  let files = isolates.map((i) => ({ to: isolateAssetPath(i.id, "fluxbc"), bytes: i.bytecode }))
  for (let f of files) assets.push({ path: f.to, sha256: hashHex(f.bytes), size: f.bytes.length })
  if (background) files.push({ to: BACKGROUND_FILE, bytes: background })
  assets.sort((a, b) => (a.path < b.path ? -1 : 1))

  let manifest = JSON.stringify({
    appId: identity.appId,
    org: identity.org,
    displayName: identity.displayName,
    ...manifestWindowSize(mode.projectDir),
    ...manifestDeclarations(mode.projectDir),
    ...(icon ? { icon } : {}),
    runtimeVersion: RUNTIME_VERSION,
    solidrtVersion: SOLIDRT_VERSION,
    bundle: { path: "bundle.fluxbc", sha256: hashHex(bytecode), size: bytecode.length },
    ...(background ? { background: { path: BACKGROUND_FILE, sha256: hashHex(background), size: background.length } } : {}),
    ...(assets.length ? { assets } : {}),
    ...(fonts.length ? { fonts } : {}),
  })
  return { manifest, copies, files, fonts }
}

/**
 * Write the folder. An existing output dir is only reused when it is empty or
 * already a pack folder (has a manifest.json) - then the files this pack owns
 * (runner, manifest, bundle, assets/) are replaced; anything else in it is
 * left alone but never a reason to touch an unrelated directory.
 */
export function writePackFolder(outDir: string, runnerPath: string, bytecode: Buffer, folder: PackFolder) {
  let existing = existsSync(outDir) ? readdirSync(outDir) : null
  if (existing && existing.length > 0 && !existing.includes("manifest.json")) {
    fail(`${resolve(outDir)} exists and is not a pack folder; choose another --output`)
  }

  let runnerName = "solidrt" + (process.platform === "win32" ? ".exe" : "")
  let glLibs = runnerGlLibs(runnerPath)
  mkdirSync(outDir, { recursive: true })
  rmSync(join(outDir, "assets"), { recursive: true, force: true })
  rmSync(join(outDir, "isolates"), { recursive: true, force: true })
  for (let name of ["manifest.json", "bundle.fluxbc", BACKGROUND_FILE, runnerName, ...glLibs.map((lib) => lib.name)]) {
    rmSync(join(outDir, name), { force: true })
  }

  // Dereference: the runner path may itself be a symlink (contributor dist
  // layouts); the folder must carry the real binary.
  cpSync(runnerPath, join(outDir, runnerName), { dereference: true })
  if (process.platform !== "win32") makeExecutable(join(outDir, runnerName))
  // The runner loads its GL libraries from next to itself; a folder pack must
  // carry them like the platform package does.
  for (let lib of glLibs) {
    cpSync(lib.path, join(outDir, lib.name), { dereference: true })
  }
  writePackFiles(outDir, bytecode, folder)
}

/**
 * The pack's own files (manifest, bundle, assets/, the build outputs) into
 * `outDir`, which holds none of them yet: the folder beside a desktop
 * runner, or the inside of an iOS app bundle beside its runner
 * (ios/bundle.ts).
 */
export function writePackFiles(outDir: string, bytecode: Buffer, folder: PackFolder) {
  writeFileSync(join(outDir, "bundle.fluxbc"), bytecode)
  writeFileSync(join(outDir, "manifest.json"), folder.manifest)
  for (let { from, to } of folder.copies) {
    let dest = join(outDir, to)
    mkdirSync(dirname(dest), { recursive: true })
    cpSync(from, dest)
  }
  for (let { to, bytes } of folder.files) {
    let dest = join(outDir, to)
    mkdirSync(dirname(dest), { recursive: true })
    writeFileSync(dest, bytes)
  }
}

/** The execute bits `chmod +x` adds: owner, group and others. */
const EXECUTE_BITS = 0o111

/** Make `path` runnable, as `chmod +x` does, without a spawn. */
export function makeExecutable(path: string) {
  chmodSync(path, statSync(path).mode | EXECUTE_BITS)
}
