// @solidrt/cli/tool-env: the node surface a bun tool may use (sol tool,
// agents/tools.md). A tool takes it with a triple-slash directive at its
// top, the shape of vite/client:
//
//   /// <reference types="@solidrt/cli/tool-env" />
//
// so `sol check <package>/tools/<name>.ts` typechecks the tool on the
// flux-typed program its package uses. The tools run under bun, but bun's
// own types cannot join that program: their globals (Response, fetch,
// process) collide with the flux standards the rest of the chain is typed
// against - the same split packages/cli keeps. Nothing else includes this
// file, and a scaffolded app never roots a program at a tool. A tool that
// needs more of node's surface than this declares it here, for every tool.
// A flux tool (`<name>.flux.ts`) uses the flux:* modules instead.

declare module "node:fs" {
  export function readFileSync(path: string): Uint8Array
  export function writeFileSync(path: string, data: Uint8Array | string): void
  /** Undefined for a path that does not exist: the stat a tool gives
   * checkSourceSize (@solidrt/core/convert). */
  export function statSync(path: string, options: { throwIfNoEntry: false }): { size: number; isFile(): boolean } | undefined
}

declare module "node:path" {
  export function basename(path: string, ext?: string): string
  export function dirname(path: string): string
  export function extname(path: string): string
  export function join(...parts: string[]): string
}

declare module "node:zlib" {
  /** Throws (ERR_BUFFER_TOO_LARGE) past `maxOutputLength` bytes: the
   * bound on what an outside file inflates to. */
  export function gunzipSync(data: Uint8Array, options?: { maxOutputLength?: number }): Uint8Array
}

declare const process: {
  argv: string[]
  exit(code?: number): never
}
