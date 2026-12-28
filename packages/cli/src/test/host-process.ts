// The process of one test file, followed from its start to its end: the
// records the test host prints, apart from whatever else is on its output,
// and the stop of one that no longer gets on.

import type { ReadableStreamDefaultReader } from "node:stream/web"
import { killTree } from "../lib/kill-tree"

// Marks a stdout line as a record of the test host's, not something a
// native library printed. It starts with a control character (the ASCII
// record separator) so that nothing prints it by accident.
const RECORD_PREFIX = "\x1esol-test "
// How long the process is followed after it exited or was stopped: what it
// wrote is in its pipes already, so this only ends the wait for a process
// the tests left behind that holds them open, or for one that a kill does
// not end. Longer than the asset stage's wait of this name, since a machine
// that runs tests is a busy one and a record lost is a result lost.
const OUTPUT_DRAIN_MS = 5000

export interface HostProcess {
  pid: number
  stdout: ReadableStream<Uint8Array>
  stderr: ReadableStream<Uint8Array>
  exited: Promise<number>
}

export interface HostReader {
  /** The process is stopped when this passes without a record. */
  stallMs: number
  /** A record's JSON text. */
  onRecord: (json: string) => void
  /** A stdout line that is no record, or one the process did not end. */
  onOutput: (line: string) => void
}

type Output = ReadableStreamDefaultReader<Uint8Array>

// `whole` is false for a last line without its newline.
async function lines(
  output: Output,
  onLine: (line: string, whole: boolean) => void,
): Promise<void> {
  let decoder = new TextDecoder()
  let rest = ""
  while (true) {
    let { done, value } = await output.read()
    if (done) break
    rest += decoder.decode(value, { stream: true })
    let parts = rest.split("\n")
    rest = parts.pop()!
    for (let line of parts) onLine(line, true)
  }
  if (rest !== "") onLine(rest, false)
}

/**
 * Reads the process until it ends. Only a record shows that the file gets
 * on: a process that prints and reports nothing is stopped like a silent
 * one, and however long a file takes in all, it is not stopped while its
 * tests end.
 */
export async function followHost(
  proc: HostProcess,
  reader: HostReader,
): Promise<{ stalled: boolean; stderr: string[] }> {
  let stalled = false
  let exited = false
  let timer: ReturnType<typeof setTimeout> | undefined
  let onDrained = () => {}
  let drained = new Promise<void>((resolve) => (onDrained = resolve))
  let drain = () => {
    clearTimeout(timer)
    timer = setTimeout(onDrained, OUTPUT_DRAIN_MS)
  }
  let expectRecord = () => {
    // What is still in the pipes of a process that exited or was stopped
    // starts no new wait.
    if (exited || stalled) return
    clearTimeout(timer)
    timer = setTimeout(() => {
      stalled = true
      // With what the tests started: a file that is stopped takes its
      // processes with it.
      killTree(proc.pid)
      drain()
    }, reader.stallMs)
  }
  let onLine = (line: string, whole: boolean) => {
    // A record without its end is what a process that died left of it.
    if (!whole || !line.startsWith(RECORD_PREFIX)) return reader.onOutput(line)
    expectRecord()
    reader.onRecord(line.slice(RECORD_PREFIX.length))
  }
  let stdout = proc.stdout.getReader()
  let stderr = proc.stderr.getReader()
  let errors: string[] = []
  let exit = proc.exited.then(() => {
    exited = true
    drain()
  })
  expectRecord()
  try {
    let read = [lines(stdout, onLine), lines(stderr, (line) => errors.push(line)), exit]
    await Promise.race([Promise.all(read), drained])
  } finally {
    clearTimeout(timer)
    for (let output of [stdout, stderr]) void output.cancel().catch(() => {})
    // A record nobody could take: the process does not run on alone.
    if (!exited && !stalled) killTree(proc.pid)
  }
  return { stalled, stderr: errors }
}
