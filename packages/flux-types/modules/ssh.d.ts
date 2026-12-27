declare module "flux:ssh" {
  import type { Conn } from "flux:net"
  import type { P2pStream } from "flux:p2p"
  import type { SignalName } from "flux:process"

  /** Options for {@link connect} and {@link connectOver}. */
  type ConnectOptions = {
    username: string
    /**
     * How the user logs in. The entries are tried in this order. When the
     * server takes one of them and wants more, the next one continues.
     */
    auth: Auth | Auth[]
    /**
     * Which server is the right one. It is required and has no default. The
     * check comes before any login data leaves the device.
     *
     * A pin, or one of several, must match the key of the server. The
     * function is for a first connection: show the fingerprint to the user
     * and answer `true` or `false`. Store {@link Session.hostKey} then, and
     * pass it as the pin from the next connection on.
     */
    hostKey: HostKeyPin | HostKeyPin[] | ((key: HostKey) => boolean | Promise<boolean>)
    /** The port of the server, for {@link connect} only. Default 22. */
    port?: number
    /**
     * Give up after this many ms, or never with `Infinity`. Default 10000.
     * It covers the name lookup, the connection, the handshake and the
     * login. It does not count the time in the functions of `auth` and
     * `hostKey`, or the time to read the keys of `auth`.
     */
    timeoutMs?: number
    /**
     * How the session finds a dead link. It asks the server for a sign of
     * life each `intervalMs`, and ends with the code "disconnected" after
     * `maxMissed` questions without an answer. A write that makes no
     * progress for as long ends the session too. Default 15000 and 3.
     * `false` turns both off: then nothing finds a dead link.
     */
    keepAlive?: { intervalMs: number; maxMissed: number } | false
    /**
     * The most time in ms that a new program of the session waits until the
     * programs that were killed before it are gone. It counts from the kill.
     * An integer of 0 or more. Default 1000.
     *
     * With 0 the program starts immediately, and the server can then refuse
     * it: the call rejects with the code "refused". OpenSSH does not run what
     * it refuses. Dropbear 2022.83 can refuse a program that runs.
     *
     * The runtime closes the connection to a killed program after 1 second at
     * the latest. Thus more than 1000 has an effect only when the server
     * answers slowly. See {@link RemoteChild.kill}.
     */
    waitForKilledMs?: number
    /**
     * The algorithms to offer, best first. A list replaces the default list
     * of its class. Add an older name for an older server like this:
     * `{ kex: [...defaultAlgorithms.kex, "diffie-hellman-group14-sha1"] }`.
     * A name that is not in {@link supportedAlgorithms} throws.
     */
    algorithms?: Partial<AlgorithmLists>
    /**
     * Stops the login in every phase: the promise rejects with the reason of
     * the signal, and the connection closes. It does nothing after the login.
     */
    signal?: AbortSignal
  }

  /**
   * One way to log in: no proof, a password, a private key, or answers to
   * the questions of the server.
   *
   * `privateKey` is the text of a key: OpenSSH, PKCS#8, PKCS#1, SEC1 or PPK.
   * An encrypted key needs its `passphrase`.
   *
   * `keyboardInteractive` gives one answer for each prompt. A server can ask
   * more than once, and each time the function gets a call. A call with no
   * prompts has a text that the user must see, and its answer is not used.
   */
  type Auth =
    | "none"
    | { password: string }
    | { privateKey: string; passphrase?: string }
    | { keyboardInteractive: (challenge: Challenge) => string[] | Promise<string[]> }

  /** What a server asks in a keyboard-interactive login. */
  type Challenge = {
    name: string
    instructions: string
    /** `echo` is `false` for an answer that must not be visible, such as a password. */
    prompts: { text: string; echo: boolean }[]
  }

  /** The key that a server must have. A {@link HostKey} is one too. */
  type HostKeyPin = {
    /** `SHA256:` and unpadded base64, as `ssh-keygen -l` prints it. */
    fingerprint: string
    /**
     * The type of the key. Then the session asks for a key of this type only.
     * Always give it when you have it: a server with several keys can show
     * another one after an update, and it then looks like a wrong server.
     */
    type?: string
  }

  /** The public key of a server. */
  type HostKey = {
    /** The type, such as "ssh-ed25519". An RSA key is "ssh-rsa". */
    type: string
    /** `SHA256:` and unpadded base64, as `ssh-keygen -l` prints it. */
    fingerprint: string
    /** The key as one line of an `authorized_keys` file, without a comment. */
    publicKey: string
  }

  /** Names of algorithms by class, best first. */
  type AlgorithmLists = { kex: string[]; hostKeys: string[]; ciphers: string[]; macs: string[] }

  /** What the two sides agreed on. "In" is from the server, "out" is to the server. */
  type NegotiatedAlgorithms = {
    kex: string
    hostKey: string
    cipherIn: string
    cipherOut: string
    /** `null` when the cipher does this work itself. */
    macIn: string | null
    macOut: string | null
    /** `false` for a server without the fix for the Terrapin attack. */
    strictKex: boolean
  }

  /**
   * A login on another machine, from {@link connect} or {@link connectOver}.
   * It closes when the app drops it and everything that it made: a
   * {@link RemoteChild} and an {@link SshStream} keep it open.
   */
  export class Session {
    /** The IP of the server, or `null` for a session over a stream. */
    readonly remoteAddress: string | null
    /** The key of the server. Store it and use it as the pin the next time. */
    readonly hostKey: HostKey
    /** The entry of `auth` that completed the login. */
    readonly authMethod: "none" | "password" | "publickey" | "keyboard-interactive"
    readonly algorithms: NegotiatedAlgorithms
    /** The text that the server showed before the login, or `null`. */
    readonly banner: string | null
    /**
     * Resolves when the session ends, and never rejects. `error` is `null`
     * after {@link close}, and when the app dropped the session. The runtime
     * does not connect again: the app decides here. A program that reads this
     * property runs on until the session ends, also when it has nothing else
     * to do.
     */
    readonly closed: Promise<{ error: SshError | null }>
    /**
     * Makes a command. Nothing runs before {@link RemoteCommand.output} or
     * {@link RemoteCommand.spawn}.
     *
     * @param line  The line that the shell of the server reads. Use
     *              {@link quotePosix} for each value that is not your own text.
     */
    command(line: string, options?: CommandOptions): RemoteCommand
    /**
     * Starts the login shell of the user. Without `pty` its streams are
     * plain bytes and no terminal.
     */
    shell(options?: ShellOptions): Promise<RemoteChild>
    /** Starts a subsystem of the server, such as "sftp". */
    subsystem(name: string, options?: UnreadLimits): Promise<RemoteChild>
    /**
     * Connects to `host` and `port` from the server. The host is a name or
     * an address as the server sees it.
     */
    connect(host: string, port: number): Promise<SshStream>
    /**
     * Ends the session and everything in it. {@link closed} settles at once.
     * The streams that are open fail with the code "disconnected". A signal
     * from {@link RemoteChild.kill} before it still goes to the server. The
     * programs that it does not kill can go on.
     */
    close(): void
  }

  /**
   * How many bytes the runtime keeps of an output that the app does not
   * read: a positive integer, or `Infinity`. Default 1 MiB each.
   */
  type UnreadLimits = {
    /** A full stdout makes the program wait. */
    maxUnreadStdout?: number
    /**
     * A full stderr holds stdout too, but only once and for 2 seconds. Then
     * stderr gives what it has and fails, and stdout goes on. Call
     * `stderr.cancel()` first when the app does not want stderr: then
     * nothing waits.
     */
    maxUnreadStderr?: number
  }

  /** A terminal for the program. `term` is its `TERM`, by default "xterm-256color". */
  type Pty = { cols: number; rows: number; term?: string }

  /** Options for {@link Session.shell}. */
  type ShellOptions = UnreadLimits & {
    /**
     * Variables for the program. Most servers take only the names in their
     * configuration. For another name the call rejects with the code
     * "refused".
     */
    env?: Record<string, string>
    /** Gives the program a terminal. Its stderr then arrives in stdout. */
    pty?: Pty
  }

  /** Options for {@link Session.command}. */
  type CommandOptions = ShellOptions & {
    /**
     * Bytes for the stdin of the program. {@link RemoteCommand.output}
     * closes stdin after them. {@link RemoteCommand.spawn} leaves it open.
     */
    stdin?: string | Uint8Array
    /**
     * The time for the command in ms.
     *
     * With {@link RemoteCommand.output} it starts at the call, so the time
     * to start the program counts. Then the promise rejects with the code
     * "timeout". With {@link RemoteCommand.spawn} it starts when the program
     * runs. At its end the program is killed as {@link RemoteChild.kill} does
     * it, with the same limits.
     */
    timeoutMs?: number
    /**
     * For `output()` only. "buffer" gives stdout and stderr as `Uint8Array`,
     * and "utf8", the default, as strings.
     */
    encoding?: "buffer" | "utf8"
    /**
     * For `output()` only: the most bytes of stdout, and of stderr. Default
     * 64 MiB. With more the promise rejects with an `Error`, and the program
     * is killed as {@link RemoteChild.kill} does it, with the same limits.
     */
    maxOutputBytes?: number
  }

  /** How a program ended. */
  type RemoteStatus = {
    /** The exit code, or `null` without one. */
    code: number | null
    /** The signal that ended the program, such as "SIGTERM", or `null`. */
    signal: string | null
    /** `true` when `code` is 0. */
    success: boolean
  }

  /** The result of {@link RemoteCommand.output}. */
  type RemoteOutput = RemoteStatus & {
    /** A `Uint8Array` when `encoding` is "buffer", else a string. */
    stdout: string | Uint8Array
    /** A `Uint8Array` when `encoding` is "buffer", else a string. */
    stderr: string | Uint8Array
  }

  /** A command from {@link Session.command}. It can run more than once. */
  type RemoteCommand = {
    line: string
    /** Runs the program to its end and gives its output. */
    output(): Promise<RemoteOutput>
    /** Starts the program. Resolves when it runs on the server. */
    spawn(): Promise<RemoteChild>
  }

  /**
   * A program that runs on the server. Its connection closes when the app
   * drops it and its streams, and no `status()` waits. The runtime does not
   * kill the program then: it can go on without the app.
   */
  type RemoteChild = {
    /**
     * The stdin of the program: strings (as UTF-8) or `Uint8Array`s. A write
     * waits until the server takes the bytes. `close()` and `abort()` end
     * stdin after the writes before them, and the outputs stay readable.
     */
    stdin: WritableStream<string | Uint8Array>
    /** What the program writes, read only as fast as the app reads it. */
    stdout: ReadableStream<Uint8Array>
    /** As `stdout`. See {@link UnreadLimits.maxUnreadStderr} for one that nobody reads. */
    stderr: ReadableStream<Uint8Array>
    /**
     * Without a name: asks the server to kill the program ("SIGKILL") and
     * ends the connection to it at once. The session stays open.
     *
     * A program cannot catch "SIGKILL". Thus a script does not run its
     * `trap`, and does not clean up. Use {@link RemoteChild.close} for a
     * program that must.
     *
     * SSH does not promise that the program ends. A server can ignore the
     * signal, and Dropbear sends it to the first process of the command line
     * only. With OpenSSH a program that goes on keeps its place in the
     * session, which has 10 of them by default.
     *
     * This call does not wait. A server can refuse a new program until the
     * killed one is gone. Thus the next `output()`, `spawn()`, `shell()` or
     * `subsystem()` of this session waits for that: usually some
     * milliseconds, and at most {@link ConnectOptions.waitForKilledMs} after
     * the kill. Programs that run already do not wait.
     *
     * A server can lose a signal that comes while the program starts. The
     * runtime thus sends "SIGKILL" again when the program does not end.
     * {@link Session.close} immediately after `kill()` prevents that.
     *
     * With a name: asks the server one time to send that signal to the
     * program. A server can ignore it, or lose it while the program starts.
     * After the program ended, this does nothing.
     *
     * Nothing goes out after `close()` or after a `kill()` without a name.
     * "SIGSTOP", "SIGCONT" and the other names that SSH does not have throw a
     * `TypeError`.
     */
    kill(signal?: SignalName): void
    /**
     * Ends the connection to the program at once, and sends no signal. The
     * session stays open. The streams end after the bytes that are here
     * already, {@link RemoteChild.status} settles, and a write that waits or
     * comes later rejects.
     *
     * The program gets the end of its stdin, after the signals and the writes
     * that completed before. Thus a program that reads its stdin can stop by
     * itself and clean up. One that does not read it can go on, and with
     * OpenSSH it keeps its place in the session until it ends. The next
     * program of the session does not wait for it.
     *
     * With a `pty` this depends on the server: OpenSSH sends "SIGHUP", and
     * Dropbear tells the program nothing. Call `kill("SIGHUP")` first.
     *
     * With Dropbear a program that writes more than 2 MiB after this stops
     * until the session ends. For such a program, close `stdin`, cancel
     * `stdout` and `stderr`, and wait for {@link RemoteChild.status}.
     */
    close(): void
    /** Tells the program a new size of its terminal. Throws without `pty`. */
    resize(cols: number, rows: number): void
    /**
     * Resolves when the server reports the end of the program. After
     * `kill()` and `close()`, and when the server gives no report, `code` and
     * `signal` are both `null`. Rejects when the session ends first.
     */
    status(): Promise<RemoteStatus>
  }

  /**
   * A connection that the server made, from {@link Session.connect}: a byte
   * duplex with the shape of the `Conn` of `flux:net`.
   */
  export class SshStream {
    /**
     * What the peer sends, read only as fast as the app reads it. It ends
     * with the write side of the peer. It fails with the reason after
     * `writable.abort(reason)`.
     */
    readonly readable: ReadableStream<Uint8Array>
    /**
     * What to send: strings (as UTF-8) or `Uint8Array`s. A write waits until
     * the server takes the bytes. `close()` ends the write side, and
     * `readable` goes on. `abort(reason)` closes the connection.
     */
    readonly writable: WritableStream<string | Uint8Array>
    /**
     * Closes the connection now. `readable` ends after the bytes that are
     * here already. A write that waits or comes later rejects.
     */
    close(): void
  }

  /**
   * What goes wrong with a session. The message never holds a password, a
   * passphrase or the text of a key.
   *
   * | `code` | Meaning |
   * |---|---|
   * | "unreachable" | No connection to the host |
   * | "timeout" | No answer in time |
   * | "host-key" | The server is not the one that `hostKey` allows |
   * | "algorithms" | The two sides have no algorithm of one class in common |
   * | "key" | A private key that does not read |
   * | "auth" | The server refused each entry of `auth` |
   * | "protocol" | The server broke the rules of SSH |
   * | "disconnected" | The session ended |
   * | "refused" | The server refused a command, a variable or a connection |
   */
  export class SshError extends Error {
    readonly code:
      | "unreachable"
      | "timeout"
      | "host-key"
      | "algorithms"
      | "key"
      | "auth"
      | "protocol"
      | "disconnected"
      | "refused"
    /** With "auth": the methods that the server still takes. Empty when it ended the login. */
    readonly authMethods?: string[]
    /** With "host-key": the key that the server showed, when it showed a valid one. */
    readonly hostKey?: HostKey
    /** With "algorithms": the list of the server for the class. */
    readonly serverAlgorithms?: string[]
    /**
     * With "key": the key is encrypted and has no passphrase, the passphrase
     * is wrong, or the text is no key that the runtime reads.
     */
    readonly keyProblem?: "encrypted" | "passphrase" | "format"
  }

  type KeyType = "ssh-ed25519" | "ecdsa-sha2-nistp256"

  /** Options for {@link generateKey}. */
  type GenerateKeyOptions = {
    /** Default "ssh-ed25519". */
    type?: KeyType
    /** One line of text in both halves, such as the name of the device. */
    comment?: string
  }

  /** The public half of a key. */
  type KeyInfo = {
    type: string
    /** One line for the `authorized_keys` file of the server. */
    publicKey: string
    /** `SHA256:` and unpadded base64, as `ssh-keygen -l` prints it. */
    fingerprint: string
  }

  /** What {@link generateKey} makes. */
  type GeneratedKey = KeyInfo & {
    /** The private key in the OpenSSH format, not encrypted. Keep it secret. */
    privateKey: string
  }

  /**
   * Connects to an SSH server and logs in.
   *
   * A wrong option throws a `TypeError` at once. The promise rejects with an
   * {@link SshError}, also when the connection is lost while a function of
   * `hostKey` or `auth` runs. It rejects with the error of the app when such
   * a function throws, and with a `TypeError` when it answers with another
   * type.
   *
   * @param host  A name or an IP address.
   */
  export function connect(host: string, options: ConnectOptions): Promise<Session>

  /**
   * {@link connect} over a connection that is open, for example through
   * another session. The session takes the stream: do not use it after the
   * call. {@link Session.close} closes it. The promise rejects with an
   * `Error` when the stream is closed already.
   *
   * A session over a `P2pStream` waits while JavaScript runs, on a host with
   * one thread: the `flux` binary, an isolate, and a run without a window.
   */
  export function connectOver(
    stream: Conn | P2pStream | SshStream,
    options: ConnectOptions,
  ): Promise<Session>

  /** Makes a new key pair. The runtime stores nothing. */
  export function generateKey(options?: GenerateKeyOptions): GeneratedKey

  /**
   * Reads a private key and gives its public half. Rejects with the code
   * "key" and a `keyProblem`: use it to ask the user for a passphrase before
   * the login.
   */
  export function parsePrivateKey(key: string, options?: { passphrase?: string }): Promise<KeyInfo>

  /**
   * Quotes words for a POSIX shell and joins them with spaces. It is not for
   * a server with another shell, such as Windows.
   */
  export function quotePosix(args: string[]): string

  /** The algorithms of a session without the option `algorithms`: modern ones only. */
  export const defaultAlgorithms: AlgorithmLists

  /** Each name that the option `algorithms` takes. */
  export const supportedAlgorithms: AlgorithmLists
}
