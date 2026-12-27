// The isolate of flux/tests/ssh.test.ts: sessions and logins in a second
// engine of the app, which the test ends as a reload of the app does.
import { connect } from "flux:ssh"

// What the engine still holds when it ends.
let held = []

function login(port, pin, extra) {
  return connect("127.0.0.1", { username: "user", port, auth: "none", hostKey: pin, ...extra })
}

// A session with everything a session can have open: a program whose output
// is read, one that takes no stdin, and a promise for its end.
export async function open(port, pin) {
  let session = await login(port, pin)
  let child = await session.command("say up; hang").spawn()
  let reader = child.stdout.getReader()
  await reader.read()
  let writer = child.stdin.getWriter()
  held.push(
    session,
    child,
    reader.read(),
    writer.write(new Uint8Array(1024)),
    child.status(),
    session.closed,
  )
}

// A login that waits for a function of the app which never answers. Resolves
// when the function runs.
export async function ask(port, pin, prompts) {
  await new Promise((asked) => {
    let never = () => {
      asked()
      return new Promise(() => {})
    }
    let extra = prompts ? { auth: { keyboardInteractive: never } } : { hostKey: never }
    held.push(login(port, pin, extra))
  })
}

// A login that the server never answers, with a signal.
export async function wait(port, pin) {
  held.push(login(port, pin, { signal: new AbortController().signal }))
}
