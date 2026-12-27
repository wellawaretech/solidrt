// flux:ssh against an SSH server in this process (flux:test/ssh-server):
// commands and their streams, terminals, connections through the server,
// logins with the app's own functions, and how all of it ends. What the
// protocol does is tested in forge (forge/src/tests/ssh); here is what
// reaches JavaScript: the shapes, the errors, back-pressure, and that nothing
// outlives its last handle or its engine.
import { expect, settle, test } from "flux:test"
import { file } from "flux:fs"
import { isolate } from "flux:isolate"
import {
  connect as connectTcp,
  connectTls,
  generateCertificate,
  listen,
  listenTls,
  type Listener,
} from "flux:net"
import { Endpoint } from "flux:p2p"
import {
  type Auth,
  type Challenge,
  type ConnectOptions,
  type HostKey,
  type RemoteChild,
  Session,
  SshError,
  SshStream,
  connect,
  connectOver,
  defaultAlgorithms,
  generateKey,
  parsePrivateKey,
  quotePosix,
  supportedAlgorithms,
} from "flux:ssh"
import { type ServerOptions, type SshServer, startServer } from "flux:test/ssh-server"
import ENCRYPTED_KEY from "../../forge/src/tests/data/ssh/ed25519_enc" with { type: "text" }

const PASSPHRASE = "right"
const KIB = 1024
const MIB = 1024 * KIB
// How often a condition of the server is looked at.
const POLL_MS = 5
// How long a full stderr holds stdout (SSH_STDERR_WAIT_MS), and a time that
// is clearly before it.
const STDERR_WAIT_MS = 2000
const BEFORE_STDERR_WAIT_MS = 1500
// How often a login is raced against a settle. A settle that ends too early
// shows within a few of them.
const SETTLE_ROUNDS = 40
// How many sessions may be late in a test that needs a quick one.
const WAIT_ROUNDS = 5
// Garbage with cycles, made until the collector runs.
const GARBAGE_OBJECTS = 20_000
// In every login here that has a secret. No error may hold it.
const SECRET = "hunter2-do-not-show"

let enc = new TextEncoder()
let dec = new TextDecoder()
let sleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms))

async function until(condition: () => boolean) {
  while (!condition()) await sleep(POLL_MS)
}

// A server that takes every login, unless `options` says which.
function serve(options: ServerOptions = {}): SshServer {
  return startServer({ logins: [{}], ...options })
}

function login(server: SshServer, options: Partial<ConnectOptions> = {}): Promise<Session> {
  return connect(server.host, {
    username: "user",
    auth: "none",
    port: server.port,
    hostKey: server.hostKeys[0]!,
    ...options,
  })
}

async function reason(promise: Promise<unknown>): Promise<any> {
  try {
    await promise
  } catch (error) {
    return error
  }
  throw new Error("The promise did not reject")
}

// The SshError a promise rejects with. No error may hold a secret.
async function failure(promise: Promise<unknown>): Promise<SshError> {
  let error = await reason(promise)
  expect(error).toBeInstanceOf(SshError)
  expect(everything(error)).not.toContain(SECRET)
  return error
}

// All that an error can show.
function everything(error: any): string {
  let own = Object.getOwnPropertyNames(error).map(
    (name) => `${name}=${JSON.stringify(error[name])}`,
  )
  return [String(error), error.stack, ...own].join("\n")
}

function thrown(call: () => unknown): any {
  try {
    call()
  } catch (error) {
    return error
  }
  throw new Error("The call did not throw")
}

async function bytes(stream: ReadableStream<Uint8Array>): Promise<Uint8Array> {
  return new Uint8Array(await new Response(stream).arrayBuffer())
}

async function text(stream: ReadableStream<Uint8Array>): Promise<string> {
  return dec.decode(await bytes(stream))
}

// Reads until `wanted` arrived.
async function says(reader: ReadableStreamDefaultReader<Uint8Array>, wanted: string) {
  let seen = ""
  while (!seen.includes(wanted)) {
    let { value, done } = await reader.read()
    if (done) throw new Error(`The stream ended after "${seen}"`)
    seen += dec.decode(value, { stream: true })
  }
}

// ---- Commands ----------------------------------------------------------------

test("output gives the status and the output of a command", async () => {
  let server = serve()
  let session = await login(server)
  let command = session.command("say hello; warn oh no; exit 3")
  expect(command.line).toBe("say hello; warn oh no; exit 3")
  let result = { code: 3, signal: null, success: false, stdout: "hello\n", stderr: "oh no\n" }
  expect(await command.output()).toEqual(result)
  // A command runs again.
  expect(await command.output()).toEqual(result)
  expect(server.record().commands).toEqual([command.line, command.line])
  expect((await session.command("exit 0").output()).success).toBe(true)
  expect((await session.command("nothing-like-it").output()).code).toBe(127)
})

test("output takes stdin, and gives bytes with the encoding buffer", async () => {
  let session = await login(serve())
  let input = new Uint8Array([0, 255, 10, 13, 128])
  let result = await session.command("cat", { stdin: input, encoding: "buffer" }).output()
  expect(result.stdout).toEqual(input)
  expect(result.stderr).toEqual(new Uint8Array(0))
  expect(
    (await session.command("cat", { stdin: "caf\u00e9", encoding: "utf8" }).output()).stdout,
  ).toBe("caf\u00e9")
  // A view is its own bytes, and not its whole buffer.
  let view = input.subarray(1, 3)
  expect(
    (await session.command("cat", { stdin: view, encoding: "buffer" }).output()).stdout,
  ).toEqual(view.slice())
})

test("a spawned program has its three streams and a status", async () => {
  let session = await login(serve())
  let child = await session.command("cat; warn end; exit 4", { stdin: "first " }).spawn()
  let writer = child.stdin.getWriter()
  await writer.write("second ")
  await writer.write(enc.encode("third"))
  await writer.close()
  expect(await text(child.stdout)).toBe("first second third")
  expect(await text(child.stderr)).toBe("end\n")
  expect(await child.status()).toEqual({ code: 4, signal: null, success: false })
  // The status stays.
  expect((await child.status()).code).toBe(4)
})

test("megabytes go through a program both ways", async () => {
  let session = await login(serve())
  let input = new Uint8Array(4 * MIB).map((_, at) => at % 251)
  let child = await session.command("cat").spawn()
  let sent = new Blob([input]).stream().pipeTo(child.stdin)
  let output = await bytes(child.stdout)
  await sent
  expect(output.length).toBe(input.length)
  expect(output.every((byte, at) => byte === input[at])).toBe(true)
})

test("a stream is not read before the app reads it", async () => {
  // One line fills this stderr. The line after it would have room only if
  // something had read the first one.
  let session = await login(serve())
  let child = await session
    .command("warn one; say a; warn two; say b; warn three; say c; exit 0", { maxUnreadStderr: 1 })
    .spawn()
  expect(await text(child.stdout)).toBe("a\nb\nc\n")
  let received = ""
  let error = await reason(
    (async () => {
      for await (let chunk of child.stderr) received += dec.decode(chunk)
    })(),
  )
  expect(received).toBe("one\n")
  expect(error).toBeInstanceOf(Error)
  expect(error).not.toBeInstanceOf(SshError)
  expect(error.message).toContain("maxUnreadStderr")
  expect((await child.status()).code).toBe(0)
})

test("a stderr first read late is whole", async () => {
  let session = await login(serve())
  let child = await session.command("err 300000; say done", { maxUnreadStderr: 64 * KIB }).spawn()
  await sleep(STDERR_WAIT_MS / 4)
  let [stderr, stdout] = await Promise.all([bytes(child.stderr), text(child.stdout)])
  expect(stderr.length).toBe(300_000)
  expect(stdout).toBe("done\n")
})

test("a program goes on after its held stdout is cancelled", async () => {
  let session = await login(serve())
  let child = await session.command(`out ${16 * MIB}; warn done; exit 0`).spawn()
  let status = child.status()
  let ended = false
  status.then(() => (ended = true))
  await sleep(100)
  expect(ended).toBe(false)
  await child.stdout.cancel()
  expect(await text(child.stderr)).toBe("done\n")
  expect((await status).code).toBe(0)
})

test("a cancelled stderr holds nothing back", async () => {
  let session = await login(serve())
  let child = await session.command(`err ${8 * MIB}; say done`).spawn()
  await child.stderr.cancel()
  let started = performance.now()
  expect(await text(child.stdout)).toBe("done\n")
  expect(performance.now() - started).toBeLessThan(BEFORE_STDERR_WAIT_MS)
})

test("kill ends the program and the connection to it, and the session goes on", async () => {
  let server = serve()
  let session = await login(server)
  let child = await session.command("say up; hang").spawn()
  let reader = child.stdout.getReader()
  await says(reader, "up")
  let writer = child.stdin.getWriter()
  // More than the window: it waits.
  let write = failure(writer.write(new Uint8Array(8 * MIB)))
  child.kill()
  expect(await child.status()).toEqual({ code: null, signal: null, success: false })
  expect((await write).code).toBe("refused")
  expect((await reader.read()).done).toBe(true)
  await until(() => server.record().closed === 1)
  expect(server.record().signals).toEqual(["SIGKILL"])
  expect((await session.command("say on").output()).stdout).toBe("on\n")
})

test("close ends the connection to a program without a signal", async () => {
  let server = serve()
  // Longer than a test may take: the next program does not wait for this one.
  let session = await login(server, { waitForKilledMs: 600_000 })
  let child = await session.command("say up; stubborn; hang").spawn()
  let reader = child.stdout.getReader()
  await says(reader, "up")
  let write = failure(child.stdin.getWriter().write(new Uint8Array(8 * MIB)))
  child.close()
  // Nothing is left to kill, and a wrong name is still a wrong name.
  child.kill()
  child.kill("SIGTERM")
  expect(thrown(() => child.kill("SIGNOPE" as any))).toBeInstanceOf(TypeError)
  expect(await child.status()).toEqual({ code: null, signal: null, success: false })
  expect((await write).code).toBe("refused")
  expect((await reader.read()).done).toBe(true)
  expect((await session.command("say on").output()).stdout).toBe("on\n")
  await until(() => server.record().closed >= 1)
  expect(server.record().signals).toEqual([])
})

// For a program that must end by itself: `close` gives its output no window.
test("a program with both outputs cancelled runs to its end", async () => {
  let server = serve()
  let session = await login(server)
  // More than the window and what waits unread, on each of them.
  let child = await session.command(`drain; out ${8 * MIB}; err ${8 * MIB}; exit 3`).spawn()
  await Promise.all([child.stdin.close(), child.stdout.cancel(), child.stderr.cancel()])
  expect((await child.status()).code).toBe(3)
  expect(server.record().signals).toEqual([])
})

// A killed program that does not end gets a second signal long before the
// session's default wait is over. A machine under load can be late, so one of
// a few sessions has to show it.
test("waitForKilledMs: 0 starts the next program beside the killed one", async () => {
  let alone = false
  for (let round = 0; round < WAIT_ROUNDS && !alone; round++) {
    let server = serve()
    let session = await login(server, { waitForKilledMs: 0 })
    let child = await session.command("stubborn; hang").spawn()
    child.kill()
    expect((await session.command("say here").output()).stdout).toBe("here\n")
    alone = server.record().signals.length < 2
  }
  expect(alone).toBe(true)
})

test("the signals before a kill go out first", async () => {
  let server = serve()
  let session = await login(server)
  let child = await session.command("hang").spawn()
  child.kill("SIGTERM")
  child.kill("SIGINT")
  child.kill()
  await until(() => server.record().closed === 1)
  expect(server.record().signals).toEqual(["SIGTERM", "SIGINT", "SIGKILL"])
  // Also when the session ends at once.
  child = await session.command("hang").spawn()
  child.kill()
  session.close()
  await until(() => server.record().open === 0)
  expect(server.record().signals.length).toBe(4)
})

test("kill sends a signal by its name", async () => {
  let session = await login(serve())
  let child = await session.command("say up; signalled; die").spawn()
  await says(child.stdout.getReader(), "up")
  expect(thrown(() => child.kill("SIGSTOP"))).toBeInstanceOf(TypeError)
  expect(thrown(() => child.kill("SIGNOPE" as any))).toBeInstanceOf(TypeError)
  expect(thrown(() => child.kill(15 as any))).toBeInstanceOf(TypeError)
  child.kill("SIGTERM")
  expect(await child.status()).toEqual({ code: null, signal: "SIGTERM", success: false })
})

test("a program sees its terminal and the new size of it", async () => {
  let session = await login(serve())
  let child = await session.command("size; resized", { pty: { cols: 80, rows: 24 } }).spawn()
  let reader = child.stdout.getReader()
  await says(reader, "80x24 xterm-256color")
  expect(thrown(() => child.resize(0, 24))).toBeInstanceOf(TypeError)
  expect(thrown(() => child.resize("100" as any, 24))).toBeInstanceOf(TypeError)
  child.resize(100, 30)
  await says(reader, "100x30")
  let named = await session.command("size", { pty: { cols: 1, rows: 2, term: "vt100" } }).output()
  expect(named.stdout).toContain("1x2 vt100")
  let plain = await session.command("hang").spawn()
  expect(thrown(() => plain.resize(80, 24))).toBeInstanceOf(TypeError)
})

test("a shell and a subsystem are programs too", async () => {
  let session = await login(
    serve({ shell: "size; cat; exit 5", subsystems: [{ name: "echo", script: "cat" }] }),
  )
  let shell = await session.shell({ pty: { cols: 80, rows: 24 } })
  await shell.stdin.getWriter().close()
  expect(await text(shell.stdout)).toContain("80x24")
  expect((await shell.status()).code).toBe(5)

  let echo = await session.subsystem("echo", { maxUnreadStdout: 1000 })
  let writer = echo.stdin.getWriter()
  await writer.write("through")
  await writer.close()
  expect(await text(echo.stdout)).toBe("through")
  expect((await failure(session.subsystem("missing"))).code).toBe("refused")
})

test("a variable reaches a program, and one the server refuses is named", async () => {
  let session = await login(serve({ env: ["LANG"] }))
  expect((await session.command("env LANG", { env: { LANG: "nl_NL" } }).output()).stdout).toBe(
    "nl_NL\n",
  )
  let error = await failure(session.command("env HOME", { env: { HOME: SECRET } }).output())
  expect(error.code).toBe("refused")
  expect(error.message).toContain("HOME")
})

test("a timeout fails output, and kills what spawn started", async () => {
  let server = serve()
  let session = await login(server)
  expect((await failure(session.command("hang", { timeoutMs: 500 }).output())).code).toBe("timeout")
  let child = await session.command("say up; hang", { timeoutMs: 50 }).spawn()
  expect(await text(child.stdout)).toBe("up\n")
  expect(await child.status()).toEqual({ code: null, signal: null, success: false })
  await until(() => server.record().closed === 2)
  // On a machine under load the first one may not run yet.
  let { commands, signals } = server.record()
  expect(signals).toEqual(commands.map(() => "SIGKILL"))
})

test("an output over maxOutputBytes is an error of the app", async () => {
  let server = serve()
  let session = await login(server)
  for (let stream of ["out", "err"]) {
    let error = await reason(
      session.command(`${stream} 1001; hang`, { maxOutputBytes: 1000 }).output(),
    )
    expect(error).not.toBeInstanceOf(SshError)
    expect(error.message).toContain("maxOutputBytes")
  }
  await until(() => server.record().closed === 2)
  expect(server.record().signals).toEqual(["SIGKILL", "SIGKILL"])
  let whole = await session
    .command("out 1000", { maxOutputBytes: 1000, encoding: "buffer" })
    .output()
  expect(whole.stdout.length).toBe(1000)
  let all = await session
    .command("exit 0", { maxOutputBytes: Infinity, timeoutMs: Infinity })
    .output()
  expect(all.success).toBe(true)
})

// ---- The host key --------------------------------------------------------------

test("a session has the facts of its login", async () => {
  let server = serve({ banner: "Private machine\n" })
  let session = await login(server)
  expect(session).toBeInstanceOf(Session)
  expect(session.remoteAddress).toBe("127.0.0.1")
  expect(session.hostKey).toEqual(server.hostKeys[0])
  expect(session.hostKey).toBe(session.hostKey)
  expect(session.authMethod).toBe("none")
  expect(session.banner).toBe("Private machine\n")
  expect(session.algorithms).toEqual({
    kex: defaultAlgorithms.kex[0],
    hostKey: "ssh-ed25519",
    cipherIn: defaultAlgorithms.ciphers[0],
    cipherOut: defaultAlgorithms.ciphers[0],
    macIn: null,
    macOut: null,
    strictKex: true,
  })
  expect((await login(serve())).banner).toBeNull()
  // What the console prints of it.
  let printed = thrown(() => expect(session).toBeNull()).message
  for (let part of ["Session", "remoteAddress", "127.0.0.1", "authMethod", "Private machine"]) {
    expect(printed).toContain(part)
  }
})

test("another key than the pinned one is refused before the login", async () => {
  let server = serve({ logins: [{ password: SECRET }] })
  let other = generateKey()
  let error = await failure(
    login(server, { auth: { password: SECRET }, hostKey: { fingerprint: other.fingerprint } }),
  )
  expect(error.code).toBe("host-key")
  expect(error.hostKey).toEqual(server.hostKeys[0])
  expect(server.record().logins).toEqual([])
  // One of several pins is enough.
  let pins = [{ fingerprint: other.fingerprint }, server.hostKeys[0]!]
  expect((await login(server, { auth: { password: SECRET }, hostKey: pins })).hostKey).toEqual(
    server.hostKeys[0],
  )
})

test("a pin with a type gets the key of that type", async () => {
  let ecdsa = generateKey({ type: "ecdsa-sha2-nistp256" })
  let server = serve({ hostKeys: [generateKey().privateKey, ecdsa.privateKey] })
  let session = await login(server, {
    hostKey: { type: ecdsa.type, fingerprint: ecdsa.fingerprint },
  })
  expect(session.hostKey.publicKey).toBe(ecdsa.publicKey)
  let error = await failure(
    login(serve(), { hostKey: { type: ecdsa.type, fingerprint: ecdsa.fingerprint } }),
  )
  expect(error.code).toBe("host-key")
  expect("hostKey" in error).toBe(false)
})

test("the app decides about a host key, before any login", async () => {
  let server = serve()
  let seen: HostKey[] = []
  let logins: number[] = []
  let session = await login(server, {
    hostKey: async (key) => {
      seen.push(key)
      logins.push(server.record().logins.length)
      await sleep(POLL_MS)
      return true
    },
  })
  expect(seen).toEqual([server.hostKeys[0]])
  expect(logins).toEqual([0])
  expect((await login(server, { hostKey: () => true })).hostKey).toEqual(session.hostKey)
  let error = await failure(login(server, { hostKey: () => false }))
  expect(error.code).toBe("host-key")
  expect(error.hostKey).toEqual(server.hostKeys[0])
})

test("a hostKey function that fails gives connect its own error", async () => {
  let server = serve()
  let unhandled = 0
  addEventListener("unhandledrejection", () => unhandled++)
  let mine = new RangeError("mine")
  let fails: (() => any)[] = [
    () => {
      throw mine
    },
    () => Promise.reject(mine),
  ]
  for (let hostKey of fails) expect(await reason(login(server, { hostKey }))).toBe(mine)
  for (let answer of [undefined, null, "yes", 1, {}, Promise.resolve("yes")]) {
    let error = await reason(login(server, { hostKey: () => answer as any }))
    expect(error).toBeInstanceOf(TypeError)
    expect(error.message).toContain("hostKey")
  }
  expect(server.record().logins).toEqual([])
  await until(() => server.record().open === 0)
  expect(unhandled).toBe(0)
})

// ---- Logins --------------------------------------------------------------------

test("a password logs in, and a wrong one says what the server takes", async () => {
  let server = serve({ logins: [{ password: SECRET }, { key: generateKey().fingerprint }] })
  expect((await login(server, { auth: { password: SECRET } })).authMethod).toBe("password")
  let error = await failure(login(server, { auth: [{ password: `${SECRET}?` }, "none"] }))
  expect(error.code).toBe("auth")
  expect(error.authMethods?.toSorted()).toEqual(["password", "publickey"])
})

test("a generated key logs in", async () => {
  let key = generateKey({ comment: "test device" })
  let server = serve({ logins: [{ key: key.fingerprint }] })
  let session = await login(server, { auth: { privateKey: key.privateKey } })
  expect(session.authMethod).toBe("publickey")
})

test("an encrypted key needs its passphrase", async () => {
  let info = await parsePrivateKey(ENCRYPTED_KEY, { passphrase: PASSPHRASE })
  let server = serve({ logins: [{ key: info.fingerprint }] })
  let session = await login(server, { auth: { privateKey: ENCRYPTED_KEY, passphrase: PASSPHRASE } })
  expect(session.authMethod).toBe("publickey")
  let connections = server.record().connections
  let problem = async (auth: Auth) => {
    let error = await failure(login(server, { auth }))
    expect(error.code).toBe("key")
    return error.keyProblem
  }
  expect(await problem({ privateKey: ENCRYPTED_KEY })).toBe("encrypted")
  expect(await problem({ privateKey: ENCRYPTED_KEY, passphrase: SECRET })).toBe("passphrase")
  expect(await problem({ privateKey: SECRET })).toBe("format")
  // A key that does not read costs no connection.
  expect(server.record().connections).toBe(connections)
})

test("two proofs in a row log in", async () => {
  let key = generateKey()
  let server = serve({ logins: [{ key: key.fingerprint }, { password: SECRET }], everyLogin: true })
  let session = await login(server, {
    auth: [{ privateKey: key.privateKey }, { password: SECRET }],
  })
  expect(session.authMethod).toBe("password")
  let error = await failure(login(server, { auth: { privateKey: key.privateKey } }))
  expect(error.authMethods).toEqual(["password"])
})

test("the app answers the questions of a server", async () => {
  let server = serve({
    logins: [
      {
        rounds: [
          { prompts: [{ text: "Password: " }], answers: [SECRET] },
          {
            name: "Second factor",
            instructions: "Look at your phone",
            prompts: [{ text: "Code: ", echo: true }, { text: "Again: " }],
            answers: ["123", "456"],
          },
          { instructions: "Your password expires soon" },
          {},
        ],
      },
    ],
  })
  let seen: Challenge[] = []
  let answers: any[] = [[SECRET], Promise.resolve(["123", "456"]), undefined]
  let session = await login(server, {
    auth: {
      keyboardInteractive: (challenge) => {
        seen.push(challenge)
        return answers.shift()
      },
    },
  })
  expect(session.authMethod).toBe("keyboard-interactive")
  expect(seen).toEqual([
    { name: "", instructions: "", prompts: [{ text: "Password: ", echo: false }] },
    {
      name: "Second factor",
      instructions: "Look at your phone",
      prompts: [
        { text: "Code: ", echo: true },
        { text: "Again: ", echo: false },
      ],
    },
    { name: "", instructions: "Your password expires soon", prompts: [] },
  ])
})

test("each keyboardInteractive entry has its own function", async () => {
  let server = serve({ logins: [{ rounds: [{ prompts: [{ text: "?" }], answers: ["b"] }] }] })
  let calls: string[] = []
  let entry = (name: string): Auth => ({
    keyboardInteractive: () => {
      calls.push(name)
      return [name]
    },
  })
  await login(server, { auth: ["none", entry("a"), entry("b")] })
  expect(calls).toEqual(["a", "b"])
})

test("a keyboardInteractive function that fails gives connect its own error", async () => {
  let server = serve({ logins: [{ rounds: [{ prompts: [{ text: "?" }], answers: ["a"] }] }] })
  let mine = { not: "an error" }
  let ask = (keyboardInteractive: () => any) =>
    reason(login(server, { auth: { keyboardInteractive } }))
  expect(
    await ask(() => {
      throw mine
    }),
  ).toBe(mine)
  expect(await ask(() => Promise.reject(mine))).toBe(mine)
  for (let answer of [undefined, SECRET, [5], [], [SECRET, SECRET], { 0: SECRET, length: 1 }]) {
    let error = await ask(() => answer)
    expect(error).toBeInstanceOf(TypeError)
    expect(error.message).toContain("keyboardInteractive")
    expect(everything(error)).not.toContain(SECRET)
  }
  await until(() => server.record().open === 0)
})

test("a login that the server ends does not wait for the app", async () => {
  let rounds = [{ prompts: [{ text: "?" }], answers: ["a"] }]
  let server = serve({ logins: [{ rounds }] })
  let late: (() => void)[] = []
  let think = () =>
    new Promise<never>((_, reject) => late.push(() => reject(new Error("too late"))))
  let atHostKey = failure(login(server, { hostKey: think }))
  let atPrompt = failure(login(server, { auth: { keyboardInteractive: think } }))
  await until(() => late.length === 2)
  server.close()
  expect((await atHostKey).code).toBe("disconnected")
  expect((await atPrompt).code).toBe("disconnected")
  // What the functions do later goes nowhere, and keeps nothing in flight.
  for (let answer of late) answer()
  await settle()
})

test("a lost connection during a login is no refused login", async () => {
  let error = await failure(
    login(serve({ fault: "hang-up-at-login" }), { auth: { password: SECRET } }),
  )
  expect(error.code).toBe("disconnected")
  expect("authMethods" in error).toBe(false)
  let ended = await failure(
    login(serve({ fault: "no-other-login" }), { auth: { password: SECRET } }),
  )
  expect(ended.code).toBe("auth")
  expect(ended.authMethods).toEqual([])
})

test("an address without a server is unreachable, and a silent one a timeout", async () => {
  let listener = await listen(0, { host: "127.0.0.1" })
  let options = { username: "user", auth: { password: SECRET }, hostKey: () => true }
  let silent = await failure(
    connect("127.0.0.1", { ...options, port: listener.localPort, timeoutMs: 100 }),
  )
  expect(silent.code).toBe("timeout")
  let port = listener.localPort
  listener.close()
  expect((await failure(connect("127.0.0.1", { ...options, port }))).code).toBe("unreachable")
})

// ---- The signal ------------------------------------------------------------------

test("a signal ends a login in each phase, with its reason", async () => {
  let rounds = [{ prompts: [{ text: "?" }], answers: ["a"] }]
  let asked = 0
  let late: (() => void)[] = []
  let think = () => {
    asked++
    return new Promise<never>((_, reject) => late.push(() => reject(new Error("too late"))))
  }
  let phases: [string, ServerOptions, Partial<ConnectOptions>, (server: SshServer) => boolean][] = [
    ["handshake", { fault: "silent-after-version" }, {}, (server) => server.record().received > 0],
    ["host key", {}, { hostKey: think }, () => asked === 1],
    ["login", { fault: "silent-at-login" }, {}, (server) => server.record().logins.length === 1],
    [
      "prompts",
      { logins: [{ rounds }] },
      { auth: { keyboardInteractive: think } },
      () => asked === 2,
    ],
  ]
  for (let [phase, server, options, reached] of phases) {
    let running = serve(server)
    let controller = new AbortController()
    let mine = new Error(phase)
    let rejected = reason(login(running, { ...options, signal: controller.signal }))
    await until(() => reached(running))
    expect(running.record().open).toBe(1)
    controller.abort(mine)
    expect(await rejected).toBe(mine)
    await until(() => running.record().open === 0)
  }
  // What the functions do later goes nowhere.
  for (let answer of late) answer()
  await sleep(POLL_MS)
})

test("a signal that aborted already starts nothing", async () => {
  let server = serve()
  let signal = AbortSignal.abort("no")
  expect(await reason(login(server, { signal }))).toBe("no")
  let conn = await connectTcp(server.host, server.port)
  let options = { username: "user", auth: "none", hostKey: server.hostKeys[0]! } as const
  expect(await reason(connectOver(conn, { ...options, signal }))).toBe("no")
  // The stream is still the app's.
  expect((await connectOver(conn, options)).authMethod).toBe("none")
  expect(server.record().connections).toBe(1)
})

test("a signal does nothing after the login", async () => {
  let controller = new AbortController()
  let session = await login(serve(), { signal: controller.signal })
  controller.abort()
  expect((await session.command("say on").output()).stdout).toBe("on\n")
})

// ---- Options -----------------------------------------------------------------------

test("a wrong option throws at once and shows no value", async () => {
  let server = serve()
  let good = {
    username: "user",
    auth: { password: SECRET },
    hostKey: server.hostKeys[0]!,
    port: server.port,
  }
  let wrong: [string, any][] = [
    ["options", 5],
    ["username", { ...good, username: undefined }],
    ["username", { ...good, username: 5 }],
    ["auth", { ...good, auth: undefined }],
    ["auth", { ...good, auth: SECRET }],
    ["auth", { ...good, auth: [] }],
    ["auth", { ...good, auth: {} }],
    ["auth", { ...good, auth: [{ password: SECRET }, 5] }],
    ["auth.password", { ...good, auth: { password: [SECRET] } }],
    ["auth", { ...good, auth: { password: SECRET, privateKey: SECRET } }],
    ["auth", { ...good, auth: { password: SECRET, passphrase: SECRET } }],
    ["auth.keyboardInteractive", { ...good, auth: { keyboardInteractive: [SECRET] } }],
    ["hostKey", { ...good, hostKey: undefined }],
    ["hostKey", { ...good, hostKey: [] }],
    ["hostKey", { ...good, hostKey: server.hostKeys[0]!.fingerprint }],
    ["hostKey.fingerprint", { ...good, hostKey: {} }],
    ["hostKey.fingerprint", { ...good, hostKey: { fingerprint: "MD5:00" } }],
    ["hostKey.type", { ...good, hostKey: { ...server.hostKeys[0], type: "rsa" } }],
    ["port", { ...good, port: 0 }],
    ["port", { ...good, port: 65536 }],
    ["port", { ...good, port: 22.5 }],
    ["port", { ...good, port: "22" }],
    ["timeoutMs", { ...good, timeoutMs: 0 }],
    ["timeoutMs", { ...good, timeoutMs: NaN }],
    ["timeoutMs", { ...good, timeoutMs: "5" }],
    ["waitForKilledMs", { ...good, waitForKilledMs: -1 }],
    ["waitForKilledMs", { ...good, waitForKilledMs: 0.5 }],
    ["waitForKilledMs", { ...good, waitForKilledMs: Infinity }],
    ["waitForKilledMs", { ...good, waitForKilledMs: "0" }],
    ["keepAlive", { ...good, keepAlive: true }],
    ["keepAlive", { ...good, keepAlive: { intervalMs: 5 } }],
    ["keepAlive.maxMissed", { ...good, keepAlive: { intervalMs: 5, maxMissed: 0 } }],
    ["algorithms", { ...good, algorithms: 5 }],
    ["algorithms.kex", { ...good, algorithms: { kex: "curve25519-sha256" } }],
    ["kex", { ...good, algorithms: { kex: ["rot13"] } }],
    ["signal", { ...good, signal: {} }],
  ]
  for (let [name, options] of wrong) {
    let error = thrown(() => connect(server.host, options))
    expect(error).toBeInstanceOf(TypeError)
    expect(error.message).toContain(name)
    expect(everything(error)).not.toContain(SECRET)
  }
  expect(thrown(() => connect(5 as any, good))).toBeInstanceOf(TypeError)
  expect(thrown(() => connectOver({} as any, good))).toBeInstanceOf(TypeError)
  let mine = new Error("mine")
  let getter = Object.defineProperty({ ...good }, "username", {
    get() {
      throw mine
    },
  })
  expect(thrown(() => connect(server.host, getter))).toBe(mine)
  expect(server.record().connections).toBe(0)
})

test("a wrong option of a command throws at once", async () => {
  let server = serve()
  let session = await login(server)
  let wrong: [string, () => unknown][] = [
    ["line", () => session.command(5 as any)],
    ["line", () => session.command("a\0b")],
    ["stdin", () => session.command("cat", { stdin: 5 as any })],
    ["timeoutMs", () => session.command("cat", { timeoutMs: -1 })],
    ["maxOutputBytes", () => session.command("cat", { maxOutputBytes: 1.5 })],
    ["maxUnreadStdout", () => session.command("cat", { maxUnreadStdout: 0 })],
    ["maxUnreadStderr", () => session.shell({ maxUnreadStderr: "1" as any })],
    ["encoding", () => session.command("cat", { encoding: "latin1" as any })],
    ["env.A", () => session.command("cat", { env: { A: 5 as any } })],
    ["env", () => session.command("cat", { env: { "A=B": "c" } })],
    ["pty.rows", () => session.command("cat", { pty: { cols: 80 } as any })],
    ["terminal", () => session.command("cat", { pty: { cols: 0, rows: 1 } })],
    ["name", () => session.subsystem(undefined as any)],
    ["subsystem", () => session.subsystem("")],
    ["host", () => session.connect(5 as any, 80)],
    ["port", () => session.connect("host", 0)],
    ["port", () => session.connect("host", 65536)],
  ]
  for (let [name, call] of wrong) {
    let error = thrown(call)
    expect(error).toBeInstanceOf(TypeError)
    expect(error.message).toContain(name)
  }
  expect(server.record().channels).toBe(0)
})

test("a server with only older algorithms needs their names", async () => {
  let old = "diffie-hellman-group14-sha1"
  let server = serve({ algorithms: { kex: [old] } })
  let error = await failure(login(server))
  expect(error.code).toBe("algorithms")
  expect(error.serverAlgorithms).toEqual([old])
  let session = await login(server, { algorithms: { kex: [...defaultAlgorithms.kex, old] } })
  expect(session.algorithms.kex).toBe(old)
  expect(session.algorithms.strictKex).toBe(true)
  for (let list of ["kex", "hostKeys", "ciphers", "macs"] as const) {
    expect(defaultAlgorithms[list].length).toBeGreaterThan(0)
    expect(defaultAlgorithms[list].every((name) => supportedAlgorithms[list].includes(name))).toBe(
      true,
    )
  }
  expect(defaultAlgorithms.kex.includes(old)).toBe(false)
})

// ---- The end of a session -------------------------------------------------------------

test("close ends the session and what runs in it", async () => {
  let server = serve()
  let session = await login(server)
  let closed = session.closed
  expect(session.closed).toBe(closed)
  let child = await session.command("say up; hang").spawn()
  let reader = child.stdout.getReader()
  await says(reader, "up")
  let read = failure(reader.read())
  let status = failure(child.status())
  session.close()
  expect(await closed).toEqual({ error: null })
  expect((await read).code).toBe("disconnected")
  expect((await status).code).toBe("disconnected")
  expect((await failure(session.command("say late").output())).code).toBe("disconnected")
  expect((await failure(child.stdin.getWriter().write("late"))).code).toBe("disconnected")
  session.close()
  await until(() => server.record().open === 0)
})

test("closed tells why the server ended the session", async () => {
  let server = serve()
  let session = await login(server)
  server.disconnect("Down for maintenance")
  let { error } = await session.closed
  expect(error).toBeInstanceOf(SshError)
  expect(error!.code).toBe("disconnected")
  expect(error!.message).toContain("Down for maintenance")
  // The same for one who asks later.
  expect((await session.closed).error).toBe(error)
})

test("a session without keepalives works", async () => {
  let session = await login(serve(), { keepAlive: false, timeoutMs: Infinity })
  expect((await session.command("exit 0").output()).success).toBe(true)
  let quick = await login(serve(), { keepAlive: { intervalMs: 10, maxMissed: 100 } })
  await sleep(100)
  expect((await quick.command("exit 0").output()).success).toBe(true)
})

test("settle waits for a login and not for a program", async () => {
  let server = serve()
  let session: Session | undefined
  login(server).then((made) => (session = made))
  await settle()
  let child: RemoteChild | undefined
  session!
    .command("hang")
    .spawn()
    .then((made) => (child = made))
  await settle()
  child!.stdout.getReader().read()
  child!.status()
  session!.closed.then(() => {})
  await settle()
  expect(server.record().closed).toBe(0)
})

test("settle does not wait for the user who answers a login", async () => {
  // Both functions ask the user here, and a user answers after the settle.
  let answers: ((value: any) => void)[] = []
  let ask = () => new Promise<any>((resolve) => answers.push(resolve))
  let server = serve({
    logins: [{ rounds: [{ prompts: [{ text: "Code: " }], answers: ["123"] }] }],
  })
  let session: Session | undefined
  login(server, { hostKey: ask, auth: { keyboardInteractive: ask } }).then(
    (made) => (session = made),
  )
  await settle()
  expect(answers.length).toBe(1)
  answers[0]!(true)
  await settle()
  expect(answers.length).toBe(2)
  expect(session).toBe(undefined)
  answers[1]!(["123"])
  await settle()
  expect(session!.authMethod).toBe("keyboard-interactive")
})

test("an answer that never comes keeps nothing in flight after the login", async () => {
  // The app keeps its promises, so nothing but the end of the login frees
  // the hold.
  let kept: unknown[] = []
  let think = () => new Promise<any>((...settlers) => kept.push(settlers))
  let server = serve({
    logins: [{ rounds: [{ prompts: [{ text: "Code: " }], answers: ["123"] }] }],
  })
  let controller = new AbortController()
  let aborted = reason(login(server, { hostKey: think, signal: controller.signal }))
  let ended = failure(login(server, { auth: { keyboardInteractive: think } }))
  await until(() => kept.length === 2)
  let mine = new Error("mine")
  controller.abort(mine)
  expect(await aborted).toBe(mine)
  server.close()
  expect((await ended).code).toBe("disconnected")
  await settle()
  expect(kept.length).toBe(2)
})

test("settle waits for a login whose answer needs work in flight", async () => {
  // Each answer comes in the job that the last work in flight wakes. From
  // then on only the login is left, and it goes on by itself.
  let known = file("known-host")
  await known.write("yes")
  let options = {
    hostKey: async () => (await known.exists()) && (await known.text()) === "yes",
    auth: { keyboardInteractive: async () => [await new Blob(["123"]).text()] },
  }
  let server = serve({
    logins: [{ rounds: [{ prompts: [{ text: "Code: " }], answers: ["123"] }] }],
  })
  for (let round = 0; round < SETTLE_ROUNDS; round++) {
    let session: Session | undefined
    login(server, options).then((made) => (session = made))
    await settle()
    expect(session instanceof Session).toBe(true)
    session!.close()
  }
})

// ---- Connections through the server and under a session ----------------------------------

// Sends back what each connection sends, until its end.
async function echo(listener: Listener) {
  for await (let conn of listener) conn.readable.pipeTo(conn.writable).catch(() => {})
}

test("a connection through the server has the shape of a Conn", async () => {
  let listener = await listen(0, { host: "127.0.0.1" })
  echo(listener)
  let session = await login(serve())
  let stream = await session.connect("127.0.0.1", listener.localPort)
  expect(stream).toBeInstanceOf(SshStream)
  let writer = stream.writable.getWriter()
  await writer.write("there ")
  await writer.write(enc.encode("and back"))
  // The half-close: the answer still comes.
  await writer.close()
  expect(await text(stream.readable)).toBe("there and back")

  let closing = await session.connect("127.0.0.1", listener.localPort)
  let read = closing.readable.getReader().read()
  closing.close()
  expect((await read).done).toBe(true)
  expect((await failure(closing.writable.getWriter().write("late"))).code).toBe("refused")
  listener.close()
  expect((await failure(session.connect("127.0.0.1", listener.localPort || 1))).code).toBe(
    "refused",
  )
})

test("abort of an SshStream gives its reader the reason", async () => {
  let listener = await listen(0, { host: "127.0.0.1" })
  let session = await login(serve())
  let stream = await session.connect("127.0.0.1", listener.localPort)
  let { value: peer } = await listener[Symbol.asyncIterator]().next()
  let read = reason(stream.readable.getReader().read())
  await stream.writable.abort(new Error("gave up"))
  let error = await read
  expect(error).not.toBeInstanceOf(SshError)
  expect(error.message).toContain("gave up")
  expect((await peer!.readable.getReader().read()).done).toBe(true)
  listener.close()
})

test("a session runs over each stream of the runtime", async () => {
  let server = serve()
  let options = { username: "user", auth: "none", hostKey: server.hostKeys[0]! } as const

  let conn = await connectTcp(server.host, server.port)
  let plain = await connectOver(conn, options)
  expect(plain.remoteAddress).toBeNull()
  expect((await plain.command("say tcp").output()).stdout).toBe("tcp\n")
  // The stream is spent.
  await reason(conn.writable.getWriter().write("x"))
  let error = await reason(connectOver(conn, options))
  expect(error).not.toBeInstanceOf(SshError)
  expect(error.message).toContain("connectOver")

  let jump = await connectOver(await plain.connect(server.host, server.port), options)
  expect((await jump.command("say jump").output()).stdout).toBe("jump\n")
  // The app's old handle on the stream does not reach the session over it.
  let carrier = await plain.connect(server.host, server.port)
  let second = await connectOver(carrier, options)
  carrier.close()
  expect((await second.command("say second").output()).stdout).toBe("second\n")

  // Pipes from a listener to the server, for the two streams that need one.
  let proxy = async (stream: {
    readable: ReadableStream<Uint8Array>
    writable: WritableStream<any>
  }) => {
    let inner = await connectTcp(server.host, server.port)
    stream.readable.pipeTo(inner.writable).catch(() => {})
    inner.readable.pipeTo(stream.writable).catch(() => {})
  }
  let { cert, key, pin } = generateCertificate({ names: ["127.0.0.1"] })
  let listener = await listenTls(0, { host: "127.0.0.1", cert, key })
  let accepted = listener[Symbol.asyncIterator]().next()
  let tls = await connectTls("127.0.0.1", listener.localPort, { pin })
  proxy((await accepted).value!)
  let secure = await connectOver(tls, options)
  expect((await secure.command("say tls").output()).stdout).toBe("tls\n")
  listener.close()
})

test("a session runs over a P2pStream", async () => {
  let protocol = "ssh-test/1"
  let server = serve()
  let far = await Endpoint.create({ protocols: [protocol] })
  let near = await Endpoint.create()
  let accepted = far.accept(protocol)[Symbol.asyncIterator]().next()
  let stream = await near.connect(await far.ticket(), protocol)
  let session = connectOver(stream, {
    username: "user",
    auth: "none",
    hostKey: server.hostKeys[0]!,
  })
  let peer = (await accepted).value!
  let inner = await connectTcp(server.host, server.port)
  peer.readable.pipeTo(inner.writable).catch(() => {})
  inner.readable.pipeTo(peer.writable).catch(() => {})
  expect((await (await session).command("say p2p").output()).stdout).toBe("p2p\n")
  near.close()
  far.close()
})

// ---- Nothing stays --------------------------------------------------------------------

// Runs the collector: it starts by itself after enough garbage.
async function collect(done: () => boolean) {
  while (!done()) {
    for (let count = 0; count < GARBAGE_OBJECTS; count++) {
      let cycle: { self?: object } = {}
      cycle.self = cycle
    }
    await sleep(POLL_MS)
  }
}

test("a session closes when the app drops it, and a program keeps it open", async () => {
  let server = serve()
  let start = async () => (await login(server)).command("say up; cat").spawn()
  let child: RemoteChild | undefined = await start()
  await collect(() => true)
  // It answers, so its session is still there.
  let writer: WritableStreamDefaultWriter<string | Uint8Array> | undefined = child.stdin.getWriter()
  await writer.write("ping")
  await says(child.stdout.getReader(), "ping")
  expect(server.record().open).toBe(1)
  child = writer = undefined
  await collect(() => server.record().open === 0)

  // Its `closed` alone keeps no session, and settles.
  let closed = (async () => (await login(server)).closed)()
  await collect(() => server.record().sessions === 2 && server.record().open === 0)
  expect((await closed).error).toBeNull()
  // A login that nobody waits for closes when it is through.
  login(server)
  await collect(() => server.record().sessions === 3 && server.record().open === 0)
})

test("a program and a stream that the app drops close their channel", async () => {
  let server = serve()
  let session = await login(server)
  let listener = await listen(0, { host: "127.0.0.1" })
  echo(listener)
  await (async () => {
    await session.command("hang").spawn()
    await session.connect("127.0.0.1", listener.localPort)
  })()
  expect(server.record().channels).toBe(2)
  await collect(() => server.record().closed === 2)
  // The program can go on: nobody asked to kill it.
  expect(server.record().signals).toEqual([])
  expect((await session.command("say on").output()).stdout).toBe("on\n")
  listener.close()
})

test("an engine that stops leaves no session and no login", async () => {
  type Worker = {
    open(port: number, pin: HostKey): Promise<void>
    ask(port: number, pin: HostKey, prompts: boolean): Promise<void>
    wait(port: number, pin: HostKey): Promise<void>
  }
  let rounds = [{ prompts: [{ text: "?" }], answers: ["a"] }]
  let phases: [ServerOptions, (worker: any, server: SshServer) => Promise<void>][] = [
    [{}, (worker, server) => worker.open(server.port, server.hostKeys[0]!)],
    [{}, (worker, server) => worker.ask(server.port, server.hostKeys[0]!, false)],
    [
      { logins: [{ rounds }] },
      (worker, server) => worker.ask(server.port, server.hostKeys[0]!, true),
    ],
    [
      { fault: "silent-at-login" },
      (worker, server) => worker.wait(server.port, server.hostKeys[0]!),
    ],
  ]
  for (let [options, reach] of phases) {
    let server = serve(options)
    let worker = isolate<Worker>("ssh-worker")
    let exited = worker.exited
    await reach(worker, server)
    await until(() => server.record().open === 1)
    worker.terminate()
    expect(await exited).toBeNull()
    await until(() => server.record().open === 0)
  }
})

// ---- Keys, words and classes --------------------------------------------------------------

test("a generated key reads back", async () => {
  let key = generateKey()
  expect(key.type).toBe("ssh-ed25519")
  expect(/^SHA256:[A-Za-z0-9+/]{43}$/.test(key.fingerprint)).toBe(true)
  let { privateKey, ...info } = key
  expect(await parsePrivateKey(privateKey)).toEqual(info)
  let named = generateKey({ type: "ecdsa-sha2-nistp256", comment: "my tablet" })
  expect(/^ecdsa-sha2-nistp256 [A-Za-z0-9+/=]+ my tablet$/.test(named.publicKey)).toBe(true)
  expect(named.privateKey).toContain("BEGIN OPENSSH PRIVATE KEY")
  for (let options of [{ type: "ssh-rsa" }, { type: 5 }, { comment: "two\nlines" }, 5]) {
    let error = thrown(() => generateKey(options as any))
    expect(error).toBeInstanceOf(TypeError)
    expect(error.message.split("generateKey").length).toBe(2)
  }
})

test("parsePrivateKey says what is wrong with a key", async () => {
  let problem = async (key: string, passphrase?: string) => {
    let error = await failure(parsePrivateKey(key, { passphrase }))
    expect(error.code).toBe("key")
    return error.keyProblem
  }
  expect(await problem(ENCRYPTED_KEY)).toBe("encrypted")
  expect(await problem(ENCRYPTED_KEY, SECRET)).toBe("passphrase")
  expect(await problem(SECRET)).toBe("format")
  expect(thrown(() => parsePrivateKey(5 as any))).toBeInstanceOf(TypeError)
  expect(thrown(() => parsePrivateKey(SECRET, { passphrase: 5 as any })).message).not.toContain(
    SECRET,
  )
})

test("quotePosix quotes the words that need it", () => {
  expect(quotePosix(["ls", "-l", "my file", "it's"])).toBe("ls -l 'my file' 'it'\\''s'")
  expect(thrown(() => quotePosix("ls" as any))).toBeInstanceOf(TypeError)
  expect(thrown(() => quotePosix(["a\0"]))).toBeInstanceOf(TypeError)
})

test("the classes are there to check with, not to make", async () => {
  for (let Class of [Session, SshStream, SshError] as any[]) {
    let error = thrown(() => new Class())
    expect(error).toBeInstanceOf(TypeError)
    expect(error.message).toContain("Illegal constructor")
  }
  let error = await failure(login(serve(), { hostKey: () => false }))
  expect(error).toBeInstanceOf(Error)
  expect(error.name).toBe("SshError")
  expect(String(error)).toContain("SshError: ")
  expect(Object.keys(error).toSorted()).toEqual(["code", "hostKey"])
  expect(Flux.capabilities.includes("ssh")).toBe(true)
})
