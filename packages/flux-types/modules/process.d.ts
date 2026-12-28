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
   * The memory of the process and of this JavaScript engine. (Of Node's
   * fields, heapTotal, external and arrayBuffers are not provided.)
   */
  export function memoryUsage(): MemoryUsage
  /** What {@link memoryUsage} reports. */
  export interface MemoryUsage {
    /** The resident set size of the process, in bytes. */
    rss: number
    /** Bytes this engine's JavaScript heap holds, garbage included. */
    heapUsed: number
    /** The garbage collections of this engine since it started. */
    collections: {
      count: number
      /**
       * The time of the ones the runtime or the app started, in
       * milliseconds: the sum and the longest. The engine's own are not in
       * them.
       */
      totalMs: number
      maxMs: number
      /** The latest one, or null before the first. */
      last: GarbageCollectionRecord | null
    }
  }
  /** One garbage collection. */
  export interface GarbageCollectionRecord {
    /**
     * Why it ran: "rest" (the app was at rest), "headroom" (the heap grew by
     * the headroom of core's `garbageCollection` policy), "app"
     * ({@link collectGarbage}) or "engine" (the engine's own rule: a
     * script without a window, or growth inside one long call).
     */
    cause: "rest" | "headroom" | "app" | "engine"
    /** How long it paused the JavaScript thread, in milliseconds; null for the engine's own. */
    ms: number | null
    /** Bytes it freed; null for the engine's own. */
    freedBytes: number | null
  }
  /**
   * Collect this engine's garbage now: the objects that refer to each other
   * and that nothing else refers to. (Everything else is freed the moment
   * its last reference goes.) It blocks until done, longer the more objects
   * are alive: call it where a pause does not show, such as behind a
   * loading screen.
   */
  export function collectGarbage(): GarbageCollectionRecord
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
  /** The signals {@link kill} sends, by Node's names for them. */
  type SignalName =
    | "SIGKILL"
    | "SIGTERM"
    | "SIGINT"
    | "SIGHUP"
    | "SIGQUIT"
    | "SIGUSR1"
    | "SIGUSR2"
    | "SIGSTOP"
    | "SIGCONT"
  /**
   * Send a signal to another process, Node's `process.kill(pid, signal)`
   * with the signal as an option: SIGKILL (the default) ends it at once.
   * On Windows, which has no signals between processes, SIGKILL, SIGTERM
   * and SIGINT each end the process (TerminateProcess), as in Node, and
   * every other name throws a `TypeError`: SIGSTOP and SIGCONT do not
   * exist there.
   *
   * @param pid  The OS process id: a whole number, 0 or more (anything
   *          else is a TypeError, never truncated).
   * @param options.startedAt  With it, only the process that started then
   *          gets the signal (a start time as {@link descendants} reports
   *          it): the start is checked in the same lookup as the send, so a
   *          later process the OS gave the same pid is left alone (a window
   *          of microseconds remains between the check and the send). A
   *          whole number of milliseconds.
   * @param options.signal  One of the names of {@link SignalName}, else a
   *          `TypeError`, as is any other option of the wrong type, or
   *          options that are no object (undefined or null: none given).
   * @returns `true` when the OS took the signal; `false` when the process
   *          does not exist (or started at another time) or the OS refused.
   */
  export function kill(pid: number, options?: { startedAt?: number; signal?: SignalName }): boolean
  /**
   * Whether a process with `pid` exists. The `process.kill(pid, 0)` idiom
   * under its own name. A zombie (exited, not yet reaped) counts as gone.
   *
   * @param pid  The OS process id: a whole number, 0 or more (anything
   *          else is a TypeError, never truncated).
   * @param startedAt  With it, the process counts only if it started then
   *          (as for {@link kill}): a reused pid is not the process asked
   *          for.
   */
  export function alive(pid: number, startedAt?: number): boolean
  /**
   * Every live process below `pid`: its children, their children and so
   * on, parents before their children, `pid` itself left out. What a tool
   * that ends stops beside the children it holds a handle for (a child's
   * children are not its own). A parent link counts only when the child
   * started at or after its parent, as pids are reused; a zombie counts as
   * gone, as for {@link alive}. Empty when `pid` does not exist. No process
   * group is involved: the same on every desktop system.
   *
   * With `startedAt` (as an entry reported it), `pid` is the process that
   * started then, alive or not: when it is gone (or its pid is another
   * process's now), what it started still counts, the processes whose
   * recorded parent is `pid` and that started at or after it. Windows keeps
   * a dead parent's pid on its children, so a tool that killed a process
   * finds what it started in the moment before; unix hands such orphans to
   * init at once, and none are left to find.
   *
   * @param pid  The OS process id: a whole number, 0 or more (anything
   *          else is a TypeError, never truncated).
   * @param startedAt  The start of the process meant, as {@link descendants}
   *          reported it (undefined or null: the process that has `pid`
   *          now); anything else is a `TypeError`.
   * @returns  Each process's id, its name (the OS's short name for it, on
   *           Linux the first 15 bytes of the executable's name), and
   *           `startedAt`: when it started, in milliseconds since the Unix
   *           epoch (comparable with `Date.now()`) but only as precise as
   *           the OS reports, which is whole seconds (the value is a
   *           multiple of 1000, at or before the true start). With the
   *           pid it tells a process from a later one the OS gives the
   *           same pid: pass it to {@link alive} and {@link kill}. And
   *           `guard`: whether it is the lifeline guard of a grouped child
   *           (`flux:subprocess` `group`, Unix): a small `sh`, a child of
   *           the process that started the group, that ends the group once
   *           that process is gone. A kill of a tree leaves a guard alone:
   *           killed, it can no longer end its group, and a member of the
   *           group that left the tree outlives the host. Always `false` on
   *           Windows, where a job does that work.
   */
  export function descendants(
    pid: number,
    startedAt?: number,
  ): { pid: number; name: string; startedAt: number; guard: boolean }[]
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
   * Whether the process was started with `signal` ignored: `nohup` starts
   * its command with SIGHUP ignored, so that a hangup does not end it. A
   * listener ({@link on}) catches the signal regardless, so a tool that
   * honours `nohup` reads this first and does not subscribe. `null` where
   * the platform cannot say (Windows). The disposition the process
   * inherited, read once before the runtime installs any handler.
   *
   * @param signal  One of the names {@link on} takes; another throws a
   *                `TypeError`.
   */
  export function ignoredAtStart(signal: string): boolean | null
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
