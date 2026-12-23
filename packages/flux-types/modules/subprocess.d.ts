declare module "flux:subprocess" {
  /** Options for {@link command}. */
  type CommandOptions = {
    /** Working directory for the child. */
    cwd?: string
    /** Extra env vars, added to / overriding the inherited environment. */
    env?: Record<string, string>
    /**
     * Bytes written to the child's stdin first. With {@link Command.output}
     * stdin is closed after them; with {@link Command.spawn} it stays open for
     * the child's `stdin` stream.
     */
    stdin?: string | Uint8Array
    /** Kill the child if it has not exited within this many milliseconds. */
    timeoutMs?: number
    /**
     * "buffer" returns stdout/stderr as `Uint8Array`; the default returns them
     * as UTF-8 strings.
     */
    encoding?: "buffer" | "utf8"
    /**
     * `spawn()` only: the child outlives this engine and this process. It is
     * never killed on drop or reload, has no stdin/stdout/stderr pipes (all
     * null: `stdout`/`stderr` end at once, the first write to `stdin`
     * rejects) and runs in
     * its own process group, so a Ctrl+C to the parent does not reach it.
     * `pid`, `kill()` and `status()` still work. Cannot combine with `stdin`.
     * What a dev tool uses to launch another runtime instance. Inside a
     * grouped parent on Windows (a `group` child, or anything `sol run`
     * starts) it stays in the parent's job and ends with that group; under
     * `sol run` a server stop ends it on every platform.
     */
    detached?: boolean
    /**
     * Start the child as the head of a group that holds every process it
     * starts: a process group on Unix, a job object on Windows. `kill()`,
     * `timeoutMs` and an engine teardown then end the whole group, also a
     * process forked at that moment. The group ends when the child exits:
     * what is left in it is killed, and the status says so (`leftover`);
     * `output()` then returns at the exit, not when the last process that
     * holds its pipes is gone, and stops writing `stdin` there: a stdin the
     * child closed (at its exit or before) ends the write, not the run. It
     * also ends when this process dies: on Unix through a small `sh` guard
     * per group, a child of this process started with the child (not
     * waited for) and ended with the group. The guard shows in
     * `flux:process` `descendants()` of this process, marked `guard`: a kill
     * of this process's tree must leave it, as it is what ends the group
     * (and a member of it that left the tree) once this process is gone. A
     * console Ctrl+C does not reach the
     * group; the owner ends it. A grouped child that reads the terminal is
     * stopped by the system (Unix). Not ended on Unix: a process that left
     * the group itself (`setsid`, `setpgid`), and so a daemon that
     * double-forked. Cannot combine with `detached`. Default false: the
     * child shares this process's group.
     */
    group?: boolean
  }

  /** The buffered result of a child run to completion via {@link Command.output}. */
  type CommandOutput = {
    /** Exit code, or `null` if the child was killed by a signal. */
    code: number | null
    /** Signal name that killed the child (Unix), or `null`. */
    signal: string | null
    /** `true` when `code` is 0. */
    success: boolean
    /**
     * Whether the group still held a process when the child exited; they
     * were killed. On Linux and macOS a process that exited and whose
     * parent has not reaped it yet counts too. On Windows a process that a
     * bun or Node child started without `detached` sits in a job of
     * libuv's own, which ends it at that child's exit: it is not counted;
     * nor is the console host Windows attaches to a console child of a host
     * without a console (so a process the child itself started that is
     * named conhost.exe is read as its console host and not reported,
     * though it is ended). `null` without the {@link CommandOptions.group}
     * option.
     */
    leftover: boolean | null
    /** Captured stdout. `Uint8Array` when `encoding` is "buffer", else a string. */
    stdout: string | Uint8Array
    /** Captured stderr. `Uint8Array` when `encoding` is "buffer", else a string. */
    stderr: string | Uint8Array
  }

  /** The exit status of a spawned child (the {@link CommandOutput} shape without buffered streams). */
  type CommandStatus = {
    /** Exit code, or `null` if the child was killed by a signal. */
    code: number | null
    /** Signal name that killed the child (Unix), or `null`. */
    signal: string | null
    /** `true` when `code` is 0. */
    success: boolean
    /**
     * Whether the group still held a process when the child exited by
     * itself; they were killed. On Linux and macOS a process that exited
     * and whose parent has not reaped it yet counts too. On Windows a
     * process that a bun or Node child started without `detached` sits in a
     * job of libuv's own, which ends it at that child's exit: it is not
     * counted; nor is the console host Windows attaches to a console child
     * of a host without a console (so a process the child itself started
     * that is named conhost.exe is read as its console host and not
     * reported, though it is ended). `null` without the
     * {@link CommandOptions.group} option, and after `kill()`: its members
     * are dying with the child then, so what was left says nothing.
     */
    leftover: boolean | null
  }

  /** A running child process, returned by {@link Command.spawn}. */
  type Child = {
    /** The OS process id, if available. */
    pid: number | undefined
    /**
     * What holds the child's processes: "process-group" (Unix), "job"
     * (Windows), or `null` without the {@link CommandOptions.group} option.
     */
    group: "process-group" | "job" | null
    /** Live stdout as a stream of byte chunks, read as far as it is consumed. */
    stdout: ReadableStream<Uint8Array>
    /** Live stderr as a stream of byte chunks, read as far as it is consumed. */
    stderr: ReadableStream<Uint8Array>
    /**
     * The child's stdin as a stream: strings (as UTF-8) or `Uint8Array`s,
     * written after any {@link CommandOptions.stdin}. A write resolves once
     * the pipe took the bytes, so a producer faster than the child reads
     * sees backpressure. `close()` (and `abort()`) closes the pipe after the
     * writes so far, so the child sees EOF; a later write rejects. A body
     * piped in (`response.body.pipeTo(child.stdin)`) closes it at the end.
     */
    stdin: WritableStream<string | Uint8Array>
    /** Request termination (SIGKILL / TerminateProcess); of the whole group for a grouped child. */
    kill(): void
    /** Resolves with the exit status when the child exits. */
    status(): Promise<CommandStatus>
  }

  /** A parsed, reusable command spec. Created with {@link command}; runnable more than once. */
  type Command = {
    cmd: string
    args: string[]
    /** Run the child to completion, buffering stdout/stderr. */
    output(): Promise<CommandOutput>
    /** Spawn the child and return a handle with live stdout/stderr, a stdin stream, and control. */
    spawn(): Child
  }

  /**
   * Build a command. Arguments are always passed as an array and never through a
   * shell, so there is no shell quoting or injection to reason about, and the JS
   * is identical on every OS.
   *
   * @param cmd   The program to run.
   * @param args  Arguments, passed verbatim (no shell).
   * @param opts  cwd, env, stdin, timeoutMs, encoding, detached, group.
   */
  export function command(cmd: string, args?: string[], opts?: CommandOptions): Command

  /**
   * Cross-platform PATH lookup (handles Windows PATHEXT / .exe).
   *
   * @param cmd  Binary name to resolve.
   * @returns The absolute path to the resolved executable, or `null` if not found.
   */
  export function which(cmd: string): string | null
}