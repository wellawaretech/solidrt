declare module "flux:process" {
  /**
   * The arguments the app was started with; empty when there are none.
   * App arguments only: no executable path, no script path (deliberately
   * simpler than Node/Bun's two leading entries), so `argv[0]` is the first
   * argument.
   */
  export let argv: string[]
  /** The OS process id of this process (what a registry record or a `kill` names). */
  export let pid: number
  /** The host OS: "darwin", "win32", "linux", "android", ... */
  export let platform: string
  /** The CPU architecture: "x64", "arm64", ... */
  export let arch: string
  /**
   * Current-process memory usage. `rss` is the resident set size in bytes.
   * (Node also reports heapTotal/heapUsed/external/arrayBuffers; only rss is
   * provided for now.)
   */
  export function memoryUsage(): { rss: number }
  /**
   * The current user's home directory, or `null` when the environment does
   * not name one (HOME on unix, USERPROFILE on Windows).
   */
  export function homedir(): string | null
  /**
   * The path of the running executable, or `null` when the OS cannot name it
   * (Node's is always a string). What a dev tool spawns through
   * `flux:subprocess` to start another instance of the runtime it runs in.
   * In a packed app this is the app itself: spawning it launches that app,
   * not a bare runtime.
   */
  export let execPath: string | null
  /**
   * Terminate another process. Portable (SIGKILL / TerminateProcess), so
   * there is no signal argument, unlike Node's `process.kill(pid, signal)`.
   *
   * @param pid  The OS process id.
   * @returns `true` when the process was terminated; `false` when it does not
   *          exist or the OS refused.
   */
  export function kill(pid: number): boolean
  /**
   * Whether a process with `pid` exists. The `process.kill(pid, 0)` idiom
   * under its own name. A zombie (exited, not yet reaped) counts as gone.
   *
   * @param pid  The OS process id.
   */
  export function alive(pid: number): boolean
  /**
   * Every live process below `pid`: its children, their children and so
   * on, parents before their children, `pid` itself left out. What a tool
   * that ends stops beside the children it holds a handle for (a child's
   * children are not its own). A parent link counts only when the child
   * started at or after its parent, as pids are reused; a zombie counts as
   * gone, as for {@link alive}. Empty when `pid` does not exist. No process
   * group is involved: the same on every desktop system.
   *
   * @param pid  The OS process id.
   * @returns  Each process's id and name, the OS's short name for it (on
   *           Linux the first 15 bytes of the executable's name).
   */
  export function descendants(pid: number): { pid: number; name: string }[]
  /**
   * The process environment, snapshotted when the module is evaluated: a
   * plain object, not Node's live and writable `process.env`.
   */
  export let env: Record<string, string | undefined>
  /**
   * Ends the process with `code` as its exit status, Node's `process.exit`.
   * For a command line tool that is done or has failed: the process ends
   * inside the call, so nothing pending runs (timers, promises, requests in
   * flight); what was printed is flushed first.
   *
   * For a script run by the flux binaries. It throws anywhere else: in a
   * windowed app, which ends with `exit()` from `@solidrt/core` so its
   * `onQuit` handlers run, and in an isolate, which is not the process.
   *
   * @param code  An integer in 0..255, 0 (success) when omitted. Anything
   *              else throws.
   */
  export function exit(code?: number): never
  /**
   * Listen for an OS signal. The callback receives the signal name. Returns an
   * unsubscribe function. While a signal has a listener, the signal is caught
   * and its default action does not run (SIGINT and SIGTERM end the
   * process). Once its last listener is gone (unsubscribed, or a fired
   * {@link once}), the signal gets its default action. That is the default
   * action, not a disposition the process inherited: a SIGHUP ignored
   * under `nohup` ends the process once a listener came and went. On Windows
   * only "SIGINT" (Ctrl+C) exists: another name logs an error and its
   * listener never fires.
   *
   * @param signal  One of "SIGINT", "SIGTERM", "SIGHUP", "SIGQUIT", "SIGUSR1",
   *                "SIGUSR2".
   * @param callback  Invoked on each delivery with the signal name.
   * @returns An unsubscribe function.
   */
  export function on(signal: string, callback: (signal: string) => void): () => void
  /**
   * Like {@link on}, but the listener fires at most once and then unsubscribes.
   *
   * @param signal  One of "SIGINT", "SIGTERM", "SIGHUP", "SIGQUIT", "SIGUSR1",
   *                "SIGUSR2".
   * @param callback  Invoked once with the signal name.
   * @returns An unsubscribe function.
   */
  export function once(signal: string, callback: (signal: string) => void): () => void
}