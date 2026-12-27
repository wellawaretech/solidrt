// The connection to the server and the command that runs there, as signals
// for the screens.
import { createSignal } from "@solidrt/core"
import {
  connect,
  type Auth,
  type HostKey,
  type RemoteChild,
  type RemoteStatus,
  type Session,
} from "flux:ssh"
import { explain } from "./errors"
import { getOwnKey, hostKeyOf, saveHostKey, saveServer, type Server } from "./store"

export type State =
  | { at: "form"; problem?: unknown }
  | { at: "connecting" }
  | { at: "question"; hostKey: HostKey; accept: () => void }
  | { at: "connected"; session: Session }

let [state, setState] = createSignal<State>({ at: "form" })
export { state }

let login = new AbortController()

// `password` is null for a login with the key of the app.
export async function connectTo(server: Server, password: string | null) {
  login = new AbortController()
  setState({ at: "connecting" })
  try {
    await saveServer(server)
    let session = await connect(server.host, {
      port: server.port,
      username: server.username,
      auth:
        password === null
          ? { privateKey: (await getOwnKey()).privateKey }
          : passwordLogins(password),
      // The key from the first connection, or the question for the user.
      hostKey: hostKeyOf(server) ?? ((key) => ask(server, key)),
      signal: login.signal,
    })
    setState({ at: "connected", session })
    // Resolves at the end of the session, whatever the reason is.
    let { error } = await session.closed
    setState({ at: "form", problem: error ?? undefined })
  } catch (error) {
    setState({ at: "form", problem: login.signal.aborted ? undefined : error })
  }
}

// Ends a login in each phase, also while the question is on the screen.
export function cancelLogin() {
  login.abort()
}

// Some servers take a password only as the answer to a question. A question
// with a visible answer does not ask for a password.
function passwordLogins(password: string): Auth[] {
  return [
    { password },
    { keyboardInteractive: ({ prompts }) => prompts.map(({ echo }) => (echo ? "" : password)) },
  ]
}

function ask(server: Server, hostKey: HostKey): Promise<boolean> {
  return new Promise((resolve, reject) => {
    let accept = () => {
      setState({ at: "connecting" })
      saveHostKey(server, hostKey).then(() => resolve(true), reject)
    }
    setState({ at: "question", hostKey, accept })
  })
}

// How much of the output stays on the screen, in characters.
const OUTPUT_CHARS = 20_000

let [output, setOutput] = createSignal("")
let [running, setRunning] = createSignal(false)
// How the last command ended.
let [ending, setEnding] = createSignal("")
export { output, running, ending }

let child: RemoteChild | null = null
let stopped = false

export async function run(session: Session, line: string) {
  setOutput("")
  setEnding("")
  setRunning(true)
  stopped = false
  try {
    child = await session.command(line).spawn()
    if (stopped) child.kill()
    // The program gets no input. One that reads its input then ends.
    else await child.stdin.close()
    await Promise.all([show(child.stdout), show(child.stderr)])
    setEnding(describe(await child.status()))
  } catch (error) {
    setEnding(explain(error))
  } finally {
    child = null
    setRunning(false)
  }
}

// Kills the program. Its streams end at once, and `run` goes on after them.
export function stop() {
  stopped = true
  child?.kill()
}

async function show(stream: ReadableStream<Uint8Array>) {
  for await (let text of stream.pipeThrough(new TextDecoderStream())) {
    setOutput((before) => (before + text).slice(-OUTPUT_CHARS))
  }
}

function describe(status: RemoteStatus): string {
  if (stopped) return "Stopped"
  if (status.signal) return `Ended by ${status.signal}`
  return status.code === null ? "Ended without an exit code" : `Exit code ${status.code}`
}
