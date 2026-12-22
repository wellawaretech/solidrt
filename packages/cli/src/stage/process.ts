// The processes the asset stage starts (a tool's conversion, the bun call
// that prepares the tools): each under a bound, its output read as it comes
// and kept within limits, and a kill that ends the wait for it.
//
// A process the stage started may start one of its own, which inherits its
// pipes and holds them open past its exit: their end may never come. So
// the stage waits for the exit status, and then for the output to end at
// most OUTPUT_DRAIN_MS (after a kill, not at all), and stops reading. Such
// a process is not killed here; only the one the stage started is.

import type { Child, CommandStatus } from "flux:subprocess"

/** Why the stage ended a process: its bound passed, the stage stopped, or
 * the caller ended it (too much output). */
export type KillReason = "timeout" | "stop" | "over"

/** How long the stage reads a process's output after it exited: what it
 * wrote before its exit is in the pipe already, so this only ends the wait
 * for a child of it that holds the pipe open. */
export const OUTPUT_DRAIN_MS = 500

/** The longest line the stage keeps whole, in UTF-16 code units: a longer
 * one (a tool that prints without newlines) is cut into lines of this
 * length, so the pending part never grows without bound. */
export const MAX_LINE_LENGTH = 16 * 1024

export type Supervised = {
  /** Kill the process; its run ends with `reason` once it exited. The first
   * reason wins. */
  kill(reason: KillReason): void
  /** The exit status, and why the stage killed it (null: it ended on its
   * own; its output was read until it ended or OUTPUT_DRAIN_MS passed). */
  done: Promise<{ status: CommandStatus; killed: KillReason | null }>
}

// One output stream, read chunk by chunk until it ends or is cancelled.
function drain(stream: ReadableStream<Uint8Array>, onChunk: (bytes: Uint8Array) => void) {
  let reader = stream.getReader()
  let done = (async () => {
    try {
      for (;;) {
        let step = await reader.read()
        if (step.done) return
        if (step.value) onChunk(step.value)
      }
    } catch {
      // A cancelled or failed read ends the stream for the stage.
    }
  })()
  return { done, cancel: () => void reader.cancel().catch(() => {}) }
}

/**
 * Run `child` under `timeoutMs`: its stdin closed, its output handed to
 * `stdout` and `stderr` as it comes. Past the bound it is killed. `done`
 * resolves once the process exited and its output ended or OUTPUT_DRAIN_MS
 * passed, or, after a kill, once it exited.
 */
export function supervise(
  child: Child,
  timeoutMs: number,
  output: { stdout: (bytes: Uint8Array) => void; stderr: (bytes: Uint8Array) => void },
): Supervised {
  let killed: KillReason | null = null
  let onKilled = () => {}
  let killedNow = new Promise<void>((resolve) => (onKilled = resolve))
  let kill = (reason: KillReason) => {
    if (killed !== null) return
    killed = reason
    child.kill()
    onKilled()
  }
  let timer = setTimeout(() => kill("timeout"), timeoutMs)
  let drainTimer: ReturnType<typeof setTimeout> | null = null
  let streams = [drain(child.stdout, output.stdout), drain(child.stderr, output.stderr)]
  let done = (async () => {
    try {
      await child.stdin.close().catch(() => {})
      let status = await child.status()
      // Exited: the bound no longer applies.
      clearTimeout(timer)
      // The output ends when the last process holding it exits, which may
      // be never: after a kill it is not waited for, after an exit for a
      // short while.
      let drained = new Promise<void>((resolve) => (drainTimer = setTimeout(resolve, OUTPUT_DRAIN_MS)))
      await Promise.race([Promise.all(streams.map((stream) => stream.done)), killedNow, drained])
      return { status, killed }
    } finally {
      clearTimeout(timer)
      if (drainTimer !== null) clearTimeout(drainTimer)
      for (let stream of streams) stream.cancel()
    }
  })()
  return { kill, done }
}

/** Text in, whole lines out: `push` decodes a chunk, `end` gives the last
 * line without its newline. A line longer than MAX_LINE_LENGTH is cut. */
export function lineSplitter(onLine: (line: string) => void) {
  let decoder = new TextDecoder()
  let rest = ""
  let emit = (line: string) => onLine(line.replace(/\r$/, ""))
  return {
    push(bytes: Uint8Array) {
      rest += decoder.decode(bytes, { stream: true })
      let parts = rest.split("\n")
      rest = parts.pop() ?? ""
      for (let line of parts) {
        for (let at = 0; at < line.length || at === 0; at += MAX_LINE_LENGTH) emit(line.slice(at, at + MAX_LINE_LENGTH))
      }
      while (rest.length > MAX_LINE_LENGTH) {
        emit(rest.slice(0, MAX_LINE_LENGTH))
        rest = rest.slice(MAX_LINE_LENGTH)
      }
    },
    end() {
      rest += decoder.decode()
      if (rest) emit(rest)
      rest = ""
    },
  }
}
