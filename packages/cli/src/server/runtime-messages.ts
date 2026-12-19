// What sol says about a project's own runtime (lib/runtime.ts) when a
// target is not built: the notice when the stock binary will do, the error
// when the app imports a module only that runtime has (a `runtime:*` import,
// BundleOutput.projectModules), and the error for a project that declares no
// runtime at all. Pure, so the bun commands (lib/runtime.ts, lib/artifacts.ts)
// and the dev server (binaries.ts, a flux script) word them the same; the
// server side cannot import the bun side, the bun side imports this (as
// test/main.ts does remap.ts). `declared` is the runtime directory as
// package.json names it, whose first folder is the cargo project to build.
// `goal` is the runtime.mk goal that builds the missing target (android-client,
// ios-runtime, ...), none for the host's.

/** How to build the runtime at `declared`, for `goal` (none: the host's). */
export function runtimeBuild(declared: string, goal?: string): string {
  return `make -C ${declared.split("/")[0]}${goal ? ` ${goal}` : ""}`
}

/** `what` (a binary for a host, the libs for an ABI) is not at `path`; the stock one runs. */
export function stockRuntimeNotice(what: string, path: string, declared: string, goal?: string): string {
  return `[cli] No ${what} at ${path}; using the stock one (build the runtime with ${runtimeBuild(declared, goal)})`
}

/** The runtime staged at `folder` (built by `goal`, none: the host's) was built at `staged`, another release than the @solidrt packages' `current`. */
export function staleRuntime(folder: string, staged: string, current: string, declared: string, goal?: string): string {
  return `The runtime in ${folder} was built at ${staged} and the @solidrt packages are at ${current}; its libraries would not match what they are packed and run with. Rebuild it at this release: set the lattice tag in its Cargo.toml to v${current}, then ${runtimeBuild(declared, goal)}${goal ? "" : " (and its android and ios goals for those targets)"}.`
}

/** The runtime staged at `folder` (built by `goal`, none: the host's) records no version (built before runtime.mk stamped one). */
export function unversionedRuntime(folder: string, declared: string, goal?: string): string {
  return `[cli] ${folder} lists no version (no version.txt); rebuild the runtime with this release (${runtimeBuild(declared, goal)}) to have it checked against the @solidrt packages`
}

/** `what` is not at `path`, and the app imports `needed`, which only this runtime has. */
export function missingRuntimeBinary(what: string, path: string, needed: string, declared: string, goal?: string): string {
  return `No ${what} at ${path}: the app imports ${needed}, which only the project's runtime has. Build the runtime (${runtimeBuild(declared, goal)}) and stage it there.`
}

/** The app imports `needed` and the project declares no runtime. */
export function noRuntimeDeclared(needed: string): string {
  return `The app imports ${needed}, a module only a project runtime has, and package.json declares none ("solidrt": { "runtime": ... }, see the runtime docs, "A custom runtime").`
}
