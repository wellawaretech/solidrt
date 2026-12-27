// The module `flux:test/ssh-server`: an SSH server in the process of the
// test. Only a `flux` built in this repository has it, and not the published
// one (flux/Makefile), so it is not in the published types.

declare module "flux:test/ssh-server" {
  type HostKey = { type: string; fingerprint: string; publicKey: string }

  type Login =
    | { password: string }
    /** The key with this fingerprint. */
    | { key: string }
    /** Keyboard-interactive: each round of questions with the answers it wants. */
    | {
        rounds: {
          name?: string
          instructions?: string
          prompts?: { text: string; echo?: boolean }[]
          answers?: string[]
        }[]
      }
    /** No proof. */
    | Record<string, never>

  type ServerOptions = {
    /** Private keys. Default: one new Ed25519 key. */
    hostKeys?: string[]
    /** What it takes: one is enough, or with `everyLogin` all, in this order. */
    logins?: Login[]
    everyLogin?: boolean
    algorithms?: { kex?: string[]; hostKeys?: string[]; ciphers?: string[]; macs?: string[] }
    /** The window of each channel, in bytes. */
    window?: number
    banner?: string
    /** The variables it takes. */
    env?: string[]
    subsystems?: { name: string; script: string }[]
    /** The script of a shell. */
    shell?: string
    /** What it does wrong (`forge::ssh::test_server::Fault`). */
    fault?:
      | "silent-after-version"
      | "silent-at-login"
      | "hang-up-at-login"
      | "no-other-login"
      | "silent-at-open"
      | "silent-at-env"
      | "silent-at-command"
      | "closes-at-command"
      | "ends-twice-at-open"
  }

  type ServerRecord = {
    /** Connections it accepted, and how many of them are open. */
    connections: number
    open: number
    /** Bytes that arrived and that went out. */
    received: number
    sent: number
    /** The method of each login request. */
    logins: string[]
    /** Logins that passed. */
    sessions: number
    /**
     * Channels that clients opened, and those that ended for them: they
     * closed the channel first, or killed its program.
     */
    channels: number
    closed: number
    /** The line of each command that it ran. */
    commands: string[]
    /**
     * The signals that came, in order, such as "SIGTERM". One for a program
     * that a "SIGKILL" ended before is not here.
     */
    signals: string[]
  }

  type SshServer = {
    host: string
    port: number
    hostKeys: HostKey[]
    /** What it saw until now. */
    record(): ServerRecord
    /** Ends every session with `text` as the reason. */
    disconnect(text: string): void
    /** Closes every connection. */
    close(): void
  }

  /**
   * Starts a server on a free loopback port. It runs until `close()` or the
   * end of the test. A command line is its own
   * script: steps with a semicolon between them, such as
   * `say hello; exit 3` (`forge/src/ssh/test_program.rs`).
   */
  export function startServer(options?: ServerOptions): SshServer
}

// A private key of forge's test data, as the sol bundler inlines it with
// `with { type: "text" }`.
declare module "*/ed25519_enc" {
  const content: string
  export default content
}
