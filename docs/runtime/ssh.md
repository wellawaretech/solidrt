---
nav: SSH
---

# SSH

`flux:ssh` is an SSH client. An app logs in to a different computer, runs
programs there, and reads and writes their data as streams. It can also open
a terminal, and connect to a third computer through the server.

The client is part of the runtime. It does not start the `ssh` program. Thus
it is the same on all platforms. This includes iOS, where an app cannot start
a process, and Android, which has no `ssh` program.

The app gives all the data. `flux:ssh` does not read `~/.ssh`,
`known_hosts`, an SSH agent or an environment variable. It does not ask the
user a question.

A runtime has the capability `ssh` when it has this module. The module is in
the player and in the standard runtime. A
[custom runtime](/guides/custom-runtime/) can remove it. The reference has
[all the types](/runtime/modules/ssh/). The example app is in `examples/ssh`.

## Connect

```tsx
import { file } from "flux:fs"
import { connect, type HostKey, type HostKeyPin } from "flux:ssh"

let pinFile = file("server-key.json")

// `ask` shows the fingerprint and waits for the user.
export async function login(password: string, ask: (key: HostKey) => Promise<boolean>) {
  let pin: HostKeyPin | null = (await pinFile.exists()) ? await pinFile.json() : null
  let session = await connect("server.example.com", {
    username: "user",
    auth: { password },
    hostKey: pin ?? ask,
  })
  if (!pin) {
    let { type, fingerprint } = session.hostKey
    await pinFile.write(JSON.stringify({ type, fingerprint }))
  }
  return session
}
```

| Function | Result |
| --- | --- |
| `connect(host, options)` | A promise of a `Session`. The host is a name or an IP address. |
| `connectOver(stream, options)` | The same, on a connection that is open. Refer to [Go through a different server](#go-through-a-different-server). |

These are the options:

{{ fields packages/flux-types/modules/ssh.d.ts ConnectOptions }}

| Option | Default | What it does |
| --- | --- | --- |
| `username` | required | The user on the server. |
| `auth` | required | How the user logs in: one entry, or a list. Refer to [Log in](#log-in). |
| `hostKey` | required | Which server is the correct one. Refer to [The key of the server](#the-key-of-the-server). |
| `port` | 22 | The port of the server. `connectOver` ignores it. |
| `timeoutMs` | 10000 | The time for the name lookup, the connection, the handshake and the login. The time in the functions of `auth` and `hostKey` does not count. |
| `keepAlive` | 15000 ms, 3 times | How the session finds a connection that is dead. Refer to [The end of a session](#the-end-of-a-session). |
| `waitForKilledMs` | 1000 | The most time that a new program waits for a program that you killed. Refer to [Start a program after `kill()`](#start-a-program-after-kill). |
| `algorithms` | modern algorithms | A list for each class. Refer to [Algorithms](#algorithms). |
| `signal` | none | Stops the login. It does nothing after the login. |

An incorrect option throws a `TypeError` immediately. All other problems
reject the promise, usually with an [`SshError`](#errors).

These are the properties of the session:

| Property | What it is |
| --- | --- |
| `remoteAddress` | The IP address of the server. It is `null` for a session of `connectOver`. |
| `hostKey` | The key of the server: `type`, `fingerprint` and `publicKey`. |
| `authMethod` | The type of login that passed: `"none"`, `"password"`, `"publickey"` or `"keyboard-interactive"`. |
| `algorithms` | The algorithms that the two sides use. |
| `banner` | The text that the server showed before the login, or `null`. |
| `closed` | A promise that resolves at the end of the session. |

## The key of the server

Each SSH server has a key. The key tells the app that this is the correct
server, and not a different computer that answers in its place. The check
comes before the app sends the password or a login with a key.

`hostKey` is required, and it has no default. It takes one of these:

| Value | Use |
| --- | --- |
| A function | The first connection. It gets the key and answers `true` or `false`. It can return a promise. |
| `{ type, fingerprint }` | All the subsequent connections: the pin. A different key ends the login. |
| A list of pins | A server that gets a new key soon, or a name with more than one server. |

On the first connection, show the fingerprint to the user. The user compares
it with the fingerprint of the server. This command shows it on the server:

```sh
ssh-keygen -l -f /etc/ssh/ssh_host_ed25519_key.pub
```

Then keep `type` and `fingerprint`, and use them as the pin.

Always keep the `type` with the fingerprint. A server can have more than one
key. With the `type`, the server shows the same key each time. Without it, the
server can show a different key after an update, and the login ends.

A login with an incorrect key rejects with the code `host-key`. The property
`hostKey` of the error has the new key. Do not accept the new key without a
question: show it to the user, as on the first connection.

## Log in

`auth` takes one of these entries, or a list of them:

{{ decl packages/flux-types/modules/ssh.d.ts Auth }}

| Entry | Login |
| --- | --- |
| `"none"` | No proof. Some devices on a private network accept it. |
| `{ password }` | A password. |
| `{ privateKey, passphrase }` | A key. `privateKey` is the text of the key, not a path. Refer to [Keys](#keys). |
| `{ keyboardInteractive }` | The answers to the questions of the server, for example a password and a code. |

The client tries the entries in the order of the list. When a server wants
more than one, the client continues with the next entry. `authMethod` of the
session is the last entry that the server accepted.

The function of `keyboardInteractive` gets the `prompts` of the server. It
returns one answer for each prompt. `echo` is `false` for an answer that must
not be visible. Do not send the password as the answer to a prompt with
`echo: true`: such a prompt asks for something different. The server can ask
more than one time. When `prompts` is empty, show the text in `instructions`
to the user. The answer is not used then.

Many servers ask for the password with this type of login only. Thus a login
with a password frequently has two entries:

```tsx
import type { Auth } from "flux:ssh"

export function withPassword(password: string): Auth[] {
  return [
    { password },
    { keyboardInteractive: ({ prompts }) => prompts.map(({ echo }) => (echo ? "" : password)) },
  ]
}
```

When the server accepts no entry, the promise rejects with the code `auth`.
`authMethods` of the error tells what the server accepts.

## Keys

| Function | Result |
| --- | --- |
| `generateKey(options?)` | A new key: `privateKey`, `publicKey`, `fingerprint` and `type`. |
| `parsePrivateKey(text, options?)` | A promise of the public half: `publicKey`, `fingerprint` and `type`. |

{{ fields packages/flux-types/modules/ssh.d.ts GenerateKeyOptions }}

| Option | Default | What it does |
| --- | --- | --- |
| `type` | `"ssh-ed25519"` | The type of the key. Use `"ecdsa-sha2-nistp256"` for a server that does not know Ed25519. |
| `comment` | none | One line of text in the key, for example the name of the device. |

Make a key on each device, and keep it in the storage of the app:

```tsx
import { file } from "flux:fs"
import { generateKey, parsePrivateKey } from "flux:ssh"

let keyFile = file("id_ed25519")

export async function deviceKey() {
  if (await keyFile.exists()) {
    let privateKey = await keyFile.text()
    return { ...(await parsePrivateKey(privateKey)), privateKey }
  }
  let key = generateKey({ comment: "my-app" })
  await keyFile.write(key.privateKey, { private: true, atomic: true })
  return key
}
```

Obey these rules for a private key:

- Keep it in a file in the storage of the app. A relative path is a path in
  that storage. Do not put it in `assets/`: each user of the app can read
  the assets.
- Write the file with `private: true`. Then only the user who runs the app can
  read it. Without this option, other users of the computer can often read
  the file. The option makes the file private before the data goes in.
- Write it with `atomic: true` also. Then a crash does not leave a part of a
  key.
- Never send it. The server gets only `publicKey`. Add that line to the file
  `~/.ssh/authorized_keys` on the server.

`generateKey` does not encrypt the key, and the runtime does not keep it.

The client reads these formats:

| Format | Encrypted |
| --- | --- |
| OpenSSH | yes |
| PKCS#8 | yes |
| PKCS#1 (RSA) | only with AES-128-CBC, which `ssh-keygen -m PEM` writes |
| SEC1 (ECDSA) | no |
| PPK (PuTTY) | yes |

For a PEM file with a different encryption, `ssh-keygen -p -f <file>` writes
the key again in the OpenSSH format. A key that the client cannot read rejects with
the code `key`. `keyProblem` of the error tells the reason:

| `keyProblem` | Reason |
| --- | --- |
| `encrypted` | The key is encrypted, and there is no `passphrase`. |
| `passphrase` | The `passphrase` is incorrect. |
| `format` | The text is not a key, or the client does not read this format. An RSA key of more than 8192 bits also gives this. |

To ask for the passphrase before the login, call `parsePrivateKey` first.

## Install the key of the app

Frequently a user has only a password at first. Then log in with the password
one time, add the key of the app to the server, and use the key from then on:

```tsx
import { file } from "flux:fs"
import { connect, quotePosix, type Auth, type GeneratedKey, type HostKey } from "flux:ssh"

// Runs in the shell of the user on the server.
const ADD_KEY = `
  umask 077
  mkdir -p ~/.ssh && cd ~/.ssh && touch authorized_keys || exit 1
  if ! grep -qxF "$key" authorized_keys; then
    if [ -n "$(tail -c 1 authorized_keys)" ]; then echo >> authorized_keys; fi
    printf '%s\\n' "$key" >> authorized_keys
  fi`

// `password` is the login that the user types. `ask` shows the fingerprint.
export async function firstLogin(
  host: string,
  username: string,
  password: Auth[],
  key: GeneratedKey,
  ask: (key: HostKey) => Promise<boolean>,
) {
  let first = await connect(host, { username, auth: password, hostKey: ask })
  let added = await first
    .command(`key=${quotePosix([key.publicKey])}${ADD_KEY}`)
    .output()
    .finally(() => first.close())
  if (!added.success) throw new Error(`The server did not take the key: ${added.stderr}`)

  // The same server, and now with the key.
  let { type, fingerprint } = first.hostKey
  let hostKey = { type, fingerprint }
  let session = await connect(host, { username, auth: { privateKey: key.privateKey }, hostKey })
  try {
    await file("server-key.json").write(JSON.stringify(hostKey))
  } catch (error) {
    session.close()
    throw error
  }
  return session
}
```

The command prevents these errors:

| Error | What prevents it |
| --- | --- |
| The last line of `authorized_keys` has no newline. The new key then becomes a part of that line, and the two keys do not work. | `tail` reads the last character. `echo` adds the newline. |
| Other users can write in `~/.ssh`. The server then ignores the keys. | `umask 077` makes a new folder and a new file private. It does not change a folder that is there. |
| The key is in the file two times after a second login with the password. | `grep` looks for the line first. |

The second login shows that the key works. Keep the pin and forget the
password only after it. The command is for a server with a POSIX shell. Some
devices keep the keys in a different file, for example
`/etc/dropbear/authorized_keys`. The second login then fails with the code
`auth`.

## Run a command

```tsx
import { quotePosix, type Session } from "flux:ssh"

export async function lastLines(session: Session, path: string) {
  let result = await session.command("tail -n 100 " + quotePosix([path])).output()
  if (!result.success) throw new Error(`tail ended with ${result.code}: ${result.stderr}`)
  return result.stdout as string
}
```

| Function | Result |
| --- | --- |
| `session.command(line, options?)` | A command. It does not run at this time. |
| `command.output()` | Runs the command to its end. A promise of `code`, `signal`, `success`, `stdout` and `stderr`. |
| `command.spawn()` | Starts the command. A promise of a `RemoteChild` with streams. |
| `quotePosix(words)` | The words as text for a POSIX shell. |

The shell of the user on the server reads the line. Thus a space, a `$` or a
`;` in a value has an effect. Use `quotePosix` for each value that is not
your own text, for example a file name. It is not for a server with a
different shell, for example Windows.

A program that ends with a code that is not 0 does not reject the promise.
`success` is `false` then.

These are the options of a command:

{{ fields packages/flux-types/modules/ssh.d.ts CommandOptions ShellOptions UnreadLimits }}

| Option | Default | What it does |
| --- | --- | --- |
| `stdin` | none | The input of the program. `output()` closes the input after it. `spawn()` keeps it open. |
| `timeoutMs` | none | The time for the program. Refer to [Stop a program](#stop-a-program). |
| `encoding` | `"utf8"` | For `output()`: `"utf8"` gives strings, and `"buffer"` gives `Uint8Array`s. |
| `maxOutputBytes` | 64 MiB | For `output()`: the limit for `stdout`, and for `stderr`. More output rejects the promise with an `Error`. |
| `env` | none | Variables for the program. Most servers accept only the names in their configuration. A different name rejects with the code `refused`. |
| `pty` | none | A terminal for the program. Refer to [Open a terminal](#open-a-terminal). |
| `maxUnreadStdout` | 1 MiB | How much output the runtime keeps when the app does not read it. A full `stdout` makes the program wait. |
| `maxUnreadStderr` | 1 MiB | The same for `stderr`. |

To set a variable on a server that refuses it, write it in the line:
`LANG=C sort names.txt`.

## Read and write while a program runs

`spawn()` gives the streams of the program:

| Member of `RemoteChild` | What it is |
| --- | --- |
| `stdin` | A `WritableStream` of strings and `Uint8Array`s. A write waits until the server takes the bytes. |
| `stdout`, `stderr` | A `ReadableStream` of `Uint8Array`s. |
| `status()` | A promise of `code`, `signal` and `success` at the end of the program. |
| `resize(cols, rows)` | Tells the program a new size of its terminal. |
| `kill(signal?)`, `close()` | Refer to [Stop a program](#stop-a-program). |

```tsx
import type { Session } from "flux:ssh"

export async function follow(session: Session, onText: (text: string) => void) {
  let child = await session.command("journalctl --follow --lines 20").spawn()
  // Nobody reads stderr here.
  await child.stderr.cancel()
  for await (let text of child.stdout.pipeThrough(new TextDecoderStream())) onText(text)
  return child.status()
}
```

Read the two outputs, or cancel the one that you do not want. When `stderr`
is full and the app does not read it, `stdout` waits for 2 seconds, one
time. Then `stderr` fails and `stdout` continues.

There is no SFTP. To copy a file, use the streams of `cat`:

```tsx
import { file } from "flux:fs"
import { quotePosix, type Session } from "flux:ssh"

export async function upload(session: Session, from: string, to: string) {
  let child = await session.command("cat > " + quotePosix([to])).spawn()
  let source = await file(from).blob()
  await source.stream().pipeTo(child.stdin)
  let { success } = await child.status()
  if (!success) throw new Error(`The server did not write ${to}`)
}

export async function download(session: Session, from: string, to: string) {
  let command = session.command("cat " + quotePosix([from]), { encoding: "buffer" })
  let { success, stdout } = await command.output()
  if (!success) throw new Error(`The server did not read ${from}`)
  await file(to).write(stdout, { atomic: true })
}
```

`pipeTo` closes `stdin` at the end of the file. A program that reads its input
to the end waits for this. When the program ends before the end of the file,
`pipeTo` rejects with the code `refused`.

`output()` keeps the full file in memory, and `maxOutputBytes` is the limit for
it: 64 MiB by default. For a larger file, read the stream and write each part
to the disk:

```tsx
import { file } from "flux:fs"
import { quotePosix, type Session } from "flux:ssh"

export async function downloadLarge(session: Session, from: string, to: string) {
  let child = await session.command("cat " + quotePosix([from])).spawn()
  await child.stderr.cancel()
  let part = file(to + ".part")
  await part.write("")
  for await (let bytes of child.stdout) await part.append(bytes)
  let { success } = await child.status()
  if (!success) throw new Error(`The server did not read ${from}`)
  await part.rename(to)
}
```

When the app drops a child and its streams, the runtime does not kill the
program. The program can continue without the app.

## Stop a program

| Call | Effect |
| --- | --- |
| `child.kill()` | Asks the server to kill the program, and ends the streams and `status()` immediately. The session stays open. |
| `child.kill("SIGTERM")` | Asks the server to send this signal. The streams stay open until the program ends. |
| `child.close()` | Sends no signal. Ends the streams and `status()` immediately, and the program gets the end of its `stdin`. The session stays open. Refer to [Let a program clean up](#let-a-program-clean-up). |
| `timeoutMs` with `spawn()` | Does the same as `kill()` when the program ran for this time. |
| `timeoutMs` with `output()` | The time starts at the call. At its end, the promise rejects with the code `timeout`, and the runtime does the same as `kill()`. |
| `maxOutputBytes` with `output()` | At more output, the promise rejects with an `Error`, and the runtime does the same as `kill()`. |

`status()` after `kill()`, after `close()`, and after the `timeoutMs` of
`spawn()` has no result: `code` and `signal` are `null`, and `success` is
`false`. To get the exit code of a program that reads its input, close `stdin`
only, and wait for `status()`.

SSH does not tell the client that the program stopped. Know these limits:

- A server can ignore a signal.
- After the program ended, `kill` with a name does nothing. After `close()`,
  `kill` does nothing.
- Dropbear, the server on many small devices, sends the signal only to the
  first process of the line. A program that the shell started can continue.
  Start the line with `exec` to have one process: `exec sleep 60`.
- A server can lose a signal that comes while the program starts. Wait for
  the first output before you call `kill("SIGTERM")`.
- After `kill()`, the runtime sends the signal again when the program does not
  stop. It cannot do this after `session.close()`. Before you close the
  session, wait for the first output of a program that you want to kill.
- With OpenSSH, a program that continues after `kill()` keeps its place in
  the session. Refer to [Servers are different](#servers-are-different).

### Let a program clean up

A program cannot catch the signal of `kill()`. A shell script that has a
`trap ... EXIT` does not run it. This is different from an `ssh` program that
you start with `flux:subprocess`: there, `kill()` stops `ssh` on this device,
and the script on the server continues.

Use `child.close()` for a program that must clean up, for example a script
that stops a service, runs a program and starts the service again:

```sh
trap '' PIPE
trap 'start-service' EXIT
stop-service
the-program
```

`the-program` reads its `stdin`. After `child.close()`, it reads the end of the
input and stops. Then the script starts the service again.

- The program must read its `stdin`. A program that does not read it can
  continue on the server.
- Do not write much output after the end of the input: nobody reads it. With
  OpenSSH, a program that writes gets the signal `SIGPIPE`, which stops it
  before it cleans up. A script ignores that signal with `trap '' PIPE`. With
  Dropbear, a program that writes more than 2 MiB stops until the session ends.
- For a program that writes more, do not call `close()`. Close `stdin`, cancel
  `stdout` and `stderr`, and wait for `status()`. The runtime then reads the
  output and drops it.
- With a `pty`, the server decides what the program gets. OpenSSH sends the
  signal `SIGHUP`. Dropbear tells the program nothing. Call
  `child.kill("SIGHUP")` before `child.close()`.
- The next program of the session does not wait for the cleanup. With OpenSSH,
  the script keeps its place in the session until it ends.
- `timeoutMs` and `maxOutputBytes` kill the program. When it must clean up, do
  not set `timeoutMs`: call `child.close()` from a timer of the app.

`session.close()` has the same effect on all the programs of the session.

### Start a program after `kill()`

A server needs a moment to remove a program that you killed. A server can
refuse a new program in that moment. Thus the runtime holds a new program
back until the server tells that the killed program is gone. This is usually
some milliseconds, and never more than `waitForKilledMs` after the `kill()`.
This option of `connect` is 1000 by default.

```tsx
import type { Session } from "flux:ssh"

export async function restart(session: Session) {
  let first = await session.command("exec sleep 60").spawn()
  first.kill() // Returns immediately.
  // This promise can take up to `waitForKilledMs` more.
  return session.command("exec sleep 60").spawn()
}
```

| What | Waits |
| --- | --- |
| `kill()`, and `status()` and the streams of the killed program | no |
| Programs that start after a `child.close()` | no |
| Programs of the session that run already | no |
| `output()`, `spawn()`, `shell()` and `subsystem()` of the same session, after the `kill()` | yes |
| `session.connect()`, and all other sessions | no |

The same applies after a `timeoutMs` or a `maxOutputBytes` that stopped
a program. The time counts for the `timeoutMs` of `output()`.

Set `waitForKilledMs: 0` when a new program must start immediately, for
example on a server that does not end the programs that you kill. The server
can then refuse the new program, and the promise rejects with the code
`refused`. OpenSSH does not run a program that it refuses, thus you can start
it again. Dropbear 2022.83 is different: refer to
[Servers are different](#servers-are-different).

The option does not change what occurs to the killed program. The runtime
sends the signal again when the program does not stop, and closes the
connection to it after 1 second at the latest. Thus a value of more than 1000
has an effect only when the server answers slowly.

## Open a terminal

A program gets no terminal by default. Its output arrives without changes.
With `pty`, the program has a terminal, and its `stderr` arrives in `stdout`.

{{ fields packages/flux-types/modules/ssh.d.ts Pty }}

| Field | Default | What it is |
| --- | --- | --- |
| `cols`, `rows` | required | The size of the terminal in characters. |
| `term` | `"xterm-256color"` | The variable `TERM` of the program. |

| Function | Result |
| --- | --- |
| `session.shell(options?)` | Starts the login shell of the user. A promise of a `RemoteChild`. The options are `pty`, `env`, `maxUnreadStdout` and `maxUnreadStderr`. |
| `session.subsystem(name, options?)` | Starts a subsystem of the server, for example `"sftp"`. A promise of a `RemoteChild`. |

```tsx
import type { Session } from "flux:ssh"

export async function openShell(session: Session, cols: number, rows: number) {
  let child = await session.shell({ pty: { cols, rows } })
  let input = child.stdin.getWriter()
  return {
    output: child.stdout.pipeThrough(new TextDecoderStream()),
    type: (text: string) => input.write(text),
    // Call this when the size of the view changes.
    resize: (cols: number, rows: number) => child.resize(cols, rows),
  }
}
```

The output has the escape sequences of a terminal. The app must interpret
them: `flux:ssh` has no terminal emulator.

## Go through a different server

`session.connect(host, port)` makes a TCP connection from the server. The
server looks up the name. The result is an `SshStream` with `readable`,
`writable` and `close()`, as a connection of `flux:net`.

Use it to reach a service that only the server can reach. Use it with
`connectOver` to log in to a computer behind the server:

```tsx
import { connect, connectOver, type Auth, type HostKeyPin } from "flux:ssh"

type Login = { username: string; auth: Auth; hostKey: HostKeyPin }

export async function throughGateway(gateway: Login, inner: Login) {
  let outside = await connect("gateway.example.com", gateway)
  let stream = await outside.connect("database.internal", 22)
  return connectOver(stream, inner)
}
```

The two logins are independent. The inner session checks the key of the inner
server, and the gateway cannot read its data. When the outer session ends, the
inner session ends also.

`connectOver` takes a `Conn` of `flux:net`, an `SshStream`, or a `P2pStream`
of `flux:p2p`. The session takes the stream. Do not use the stream after the
call.

A session on a `P2pStream` waits while JavaScript runs, when the runtime has
one thread. The `flux` program, an isolate and a run without a window have one
thread.

## The end of a session

`session.close()` ends the session. The programs that run can continue on the
server. A session also ends when the app drops it and all its children and
streams.

A reload during development starts the app again. Thus it ends all the
sessions, and the app must log in again.

`session.closed` resolves at the end, and it never rejects. `error` is `null`
after `close()`. In all other cases it is the reason:

```tsx
import type { Session, SshError } from "flux:ssh"

export async function watch(session: Session, onLost: (error: SshError) => void) {
  let { error } = await session.closed
  if (error) onLost(error)
}
```

The runtime does not connect again. The app decides that.

A dead connection gives no sign. Thus the session asks the server for an
answer each 15 seconds. After 3 questions without an answer, the session ends
with the code `disconnected`. Set the times with
`keepAlive: { intervalMs, maxMissed }`. With `keepAlive: false`, the runtime
does not find a dead connection.

## Errors

The promises of a session reject with an `SshError`. Use `code` to select the
text for the user. `message` is for a log. It does not contain a password, a
passphrase or a key.

| `code` | Meaning | More data |
| --- | --- | --- |
| `unreachable` | There is no connection to the host. The name is unknown, the port is closed, or there is no network. | |
| `timeout` | The server did not answer in time. | |
| `host-key` | The server is not the one that `hostKey` allows. | `hostKey`: the key that the server showed. It is not there when the server showed no key that the client can check. |
| `algorithms` | The app and the server have no algorithm in common. | `serverAlgorithms`: the list of the server. |
| `key` | The client cannot read the private key. | `keyProblem`: `encrypted`, `passphrase` or `format`. |
| `auth` | The server refused all the entries of `auth`. | `authMethods`: what the server accepts. It is empty when the server ended the login. |
| `protocol` | The server does not obey the rules of SSH, or it is not an SSH server. | |
| `disconnected` | The session ended. | |
| `refused` | The server refused a program, a variable or a connection, or a program that ended gets more input. The session stays open. | |

Three errors are not an `SshError`:

- A `TypeError` for an incorrect option.
- The error that your function of `hostKey` or `auth` throws.
- The reason of `signal`, when you stop a login.

`examples/ssh/src/errors.ts` has a text for each code.

## Algorithms

The client offers modern algorithms only. `defaultAlgorithms` has the lists,
the best name first:

| Class | Default |
| --- | --- |
| `kex` | `mlkem768x25519-sha256`, `curve25519-sha256`, `ecdh-sha2-nistp256` |
| `hostKeys` | `ssh-ed25519`, `ecdsa-sha2-nistp256`, `ecdsa-sha2-nistp384`, `ecdsa-sha2-nistp521`, `rsa-sha2-512`, `rsa-sha2-256` |
| `ciphers` | `chacha20-poly1305@openssh.com`, `aes128-gcm@openssh.com`, `aes256-gcm@openssh.com`, `aes128-ctr`, `aes192-ctr`, `aes256-ctr` |
| `macs` | `hmac-sha2-256-etm@openssh.com`, `hmac-sha2-512-etm@openssh.com`, `hmac-sha2-256`, `hmac-sha2-512` |

An old server can have none of these. Then the login rejects with the code
`algorithms`, and `serverAlgorithms` shows the names of the server. Add an
older name for that server only:

```tsx
import { connect, defaultAlgorithms, type Auth, type HostKeyPin } from "flux:ssh"

export function connectToOldServer(host: string, auth: Auth, hostKey: HostKeyPin) {
  return connect(host, {
    username: "admin",
    auth,
    hostKey,
    algorithms: { kex: [...defaultAlgorithms.kex, "diffie-hellman-group14-sha1"] },
  })
}
```

A list replaces the default of its class. `supportedAlgorithms` has all the
names that the option takes. A different name throws a `TypeError`.

`session.algorithms` shows what the two sides use. `strictKex` is `false` for
a server without the correction for the Terrapin attack.

## Platforms

| Platform | What to know |
| --- | --- |
| iOS | The system stops an app in the background, and its connections end. `session.closed` tells it when the app comes back. |
| iOS | The system asks the user at the first connection to the local network. That connection can fail before the user answers. Let the user try again. `sol pack` writes the text of the question for an app with `internet` in its `uses`. |
| Android | The app needs `internet` in its `uses`. A new project has it. With `internet` set to `false`, the module is there, but each connection fails with `unreachable`. |

## Servers are different

| Server | What to know |
| --- | --- |
| OpenSSH | A session can have 10 programs, terminals and subsystems at the same time (`MaxSessions` in its configuration). One more rejects with `refused`. The streams of `connect` do not count. |
| Dropbear | It accepts no variables from `env`. |
| Dropbear | It takes only 24 KiB at a time by default. This limits the speed of an upload on a network with a delay, for example WiFi. Start the server with `-W 262144` for a faster upload. |
| Dropbear 2022.83 | It can refuse a program that starts at the moment when a different program ends. The code is `refused`. The program usually did not run, but in rare cases it did. Start it again only if it can run two times. Newer versions do not do this. |
| All | An RSA key of more than 8192 bits does not work. For the key of a server, the login rejects with `host-key`, and the error has no `hostKey`. |

## What is not there

- An SSH server.
- SFTP. Copy a file as [above](#read-and-write-while-a-program-runs).
- Remote forwarding, where the server listens for the app.
- Certificates for users and servers, GSSAPI, X11 and compression.
- `known_hosts`, `~/.ssh/config` and SSH agents.
