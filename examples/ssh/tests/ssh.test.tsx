// The app against an SSH server on this computer, from its first screen to a
// command that is stopped, and against servers that fail.
import { file } from "flux:fs"
import { listen } from "flux:net"
import { dirname, join } from "flux:path"
import { execPath, platform } from "flux:process"
import { generateKey, parsePrivateKey, type HostKey } from "flux:ssh"
import { command } from "flux:subprocess"
import { expect, test, type Locator, type TestApp } from "@solidrt/test"

const PASSWORD = "test-password"
const LOOPBACK = "127.0.0.1"

// The program of the server. Only a `flux` built in the SolidRT repository has
// the module flux:test/ssh-server (flux/tests/ssh-server.d.ts), and not the
// published one. It runs in a process of its own. The argument has the options, and the first line of the output
// the address.
const SERVER = `
  import { argv } from "flux:process"
  import { startServer } from "flux:test/ssh-server"
  let { host, port, hostKeys } = startServer(JSON.parse(argv[0]))
  console.log(JSON.stringify({ host, port, hostKeys }))
  setInterval(() => {}, 60_000)
`

type Server = { host: string; port: number; hostKeys: HostKey[] }

// Starts a server with the `flux` binary beside the client that runs this
// test. The server ends with the test.
async function startServer(options: object): Promise<Server> {
  let flux = join(dirname(execPath!), platform === "win32" ? "flux.exe" : "flux")
  // "-" runs the program that comes in through stdin.
  let child = command(flux, ["-", JSON.stringify(options)], { stdin: SERVER }).spawn()
  await child.stdin.close()
  let text = ""
  for await (let part of child.stdout.pipeThrough(new TextDecoderStream())) {
    text += part
    if (text.includes("\n")) return JSON.parse(text)
  }
  throw new Error("The test server did not start")
}

// The app, with this server in its form.
async function open(app: TestApp, { host, port }: { host: string; port: number }) {
  await file("server.json").write(JSON.stringify({ host, port, username: "user" }))
  let root = await app.load(() => import("../src/index.tsx"))
  await app.settle()
  // The controls get their desktop sizes at the first event of a mouse. This
  // one comes before the first tap, so the tap finds its button.
  await app.input([{ type: "pointer", action: "move", x: 0, y: 0 }])
  await app.settle()
  return root
}

// Waits for a node on the screen. settle() is not for this: it does not wait
// for a login whose next step is the answer of the user.
function shows(app: TestApp, node: Locator) {
  return app.until(() => node.exists && node.visible)
}

async function connectWithPassword(app: TestApp, server: Server, password = PASSWORD) {
  let root = await open(app, server)
  await app.tap(root.find({ text: "Password" }))
  await app.tap(root.find({ label: "password" }))
  await app.type(password)
  await app.tap(root.find({ text: "Connect" }))
  return root
}

test("the first screen shows the key of the app, and the key stays", async (app) => {
  let root = await app.load(() => import("../src/index.tsx"))
  await app.settle()
  expect(root.find({ text: "192.0.2.1" }).visible).toBe(true)
  let { publicKey } = await parsePrivateKey(await file("id_ed25519").text())
  expect(root.find({ text: publicKey }).visible).toBe(true)
  await app.tap(root.find({ text: "Copy the line" }))
  await app.settle()
  expect(app.clipboard()).toEqual({ text: publicKey })
})

test("a new server is a question, and the app keeps the answer", async (app) => {
  let server = await startServer({ logins: [{ password: PASSWORD }] })
  let root = await connectWithPassword(app, server)
  await shows(app, root.find({ text: server.hostKeys[0]!.fingerprint }))
  await app.tap(root.find({ text: "Yes, connect" }))
  await shows(app, root.find({ text: "Disconnect" }))
  let { type, fingerprint } = server.hostKeys[0]!
  expect(await file("host-keys.json").json()).toEqual({
    [`[${server.host}]:${server.port}`]: { type, fingerprint },
  })

  // The second time there is no question.
  await app.tap(root.find({ text: "Disconnect" }))
  await shows(app, root.find({ text: "Connect" }))
  expect(root.find({ text: /connection to the server/ }).exists).toBe(false)
  await app.tap(root.find({ label: "password" }))
  await app.type(PASSWORD)
  await app.tap(root.find({ text: "Connect" }))
  await app.settle()
  expect(root.find({ text: "Disconnect" }).visible).toBe(true)
})

test("No ends the login without an error", async (app) => {
  let root = await connectWithPassword(app, await startServer({ logins: [{ password: PASSWORD }] }))
  await shows(app, root.find({ text: "No" }))
  await app.tap(root.find({ text: "No" }))
  await app.settle()
  expect(root.find({ text: "Connect to a server" }).visible).toBe(true)
  expect(await file("host-keys.json").exists()).toBe(false)
})

test("another key than the accepted one ends the login, until the user forgets it", async (app) => {
  let server = await startServer({ logins: [{ password: PASSWORD }] })
  let { type, fingerprint } = generateKey()
  let name = `[${server.host}]:${server.port}`
  await file("host-keys.json").write(JSON.stringify({ [name]: { type, fingerprint } }))
  let root = await connectWithPassword(app, server)
  await app.settle()
  expect(root.find({ text: /not the server that you accepted/ }).text).toContain(
    server.hostKeys[0]!.fingerprint,
  )
  await app.tap(root.find({ text: "Forget the old key" }))
  await shows(app, root.find({ text: "Yes, connect" }))
})

test("a wrong password says what the server accepts", async (app) => {
  let root = await connectWithPassword(
    app,
    await startServer({ logins: [{ password: PASSWORD }] }),
    "wrong",
  )
  await shows(app, root.find({ text: "Yes, connect" }))
  await app.tap(root.find({ text: "Yes, connect" }))
  await app.settle()
  expect(root.find({ text: "The server refused the login. It accepts: password." }).visible).toBe(
    true,
  )
})

test("a server that asks for the password gets it", async (app) => {
  let rounds = [{ prompts: [{ text: "Password: " }], answers: [PASSWORD] }]
  let root = await connectWithPassword(app, await startServer({ logins: [{ rounds }] }))
  await shows(app, root.find({ text: "Yes, connect" }))
  await app.tap(root.find({ text: "Yes, connect" }))
  await shows(app, root.find({ text: "Disconnect" }))
})

test("the key of the app logs in, and a command shows its output", async (app) => {
  let { privateKey, fingerprint } = generateKey()
  await file("id_ed25519").write(privateKey, { private: true })
  let server = await startServer({ logins: [{ key: fingerprint }] })
  let root = await open(app, server)
  await app.tap(root.find({ text: "Connect" }))
  await shows(app, root.find({ text: "Yes, connect" }))
  await app.tap(root.find({ text: "Yes, connect" }))
  await shows(app, root.find({ text: "Disconnect" }))

  let run = async (line: string) => {
    await app.tap(root.find({ label: "command" }))
    await app.input([{ type: "key", action: "tap", key: "a", ctrl: true }])
    await app.type(line)
    await app.key("Enter")
  }
  await run("say hello; exit 3")
  await shows(app, root.find({ text: "Exit code 3" }))
  await shows(app, root.find({ text: "hello\n" }))

  // The output comes while the program runs, and Stop ends it.
  await run("say first; warn second; hang")
  await shows(app, root.find({ text: "Running..." }))
  await shows(app, root.find({ text: /^(first\nsecond|second\nfirst)\n$/ }))
  await app.tap(root.find({ text: "Stop" }))
  await shows(app, root.find({ text: "Stopped" }))
  await run("say again; exit 0")
  await shows(app, root.find({ text: "Exit code 0" }))
})

test("a host without a server is a text, and the form keeps its fields", async (app) => {
  // A port that was free a moment ago.
  let listener = await listen(0, { host: LOOPBACK })
  let port = listener.localPort
  listener.close()
  let root = await open(app, { host: LOOPBACK, port })
  await app.tap(root.find({ text: "Connect" }))
  await app.settle()
  expect(root.find({ text: /There is no connection to this host/ }).visible).toBe(true)
  expect(root.find({ text: String(port) }).visible).toBe(true)
})

test("a port that is no port is a text too", async (app) => {
  let root = await open(app, { host: LOOPBACK, port: 0 })
  await app.tap(root.find({ text: "Connect" }))
  await app.settle()
  expect(root.find({ text: /port/ }).visible).toBe(true)
})
