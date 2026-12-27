// A text for the user for each error of flux:ssh. The `message` of an error
// is for a log: it names the phase and the server.
import { SshError } from "flux:ssh"

const KEY_PROBLEMS = {
  encrypted: "The private key is encrypted. It needs a passphrase.",
  passphrase: "The passphrase of the private key is wrong.",
  format: "The private key is damaged, or it has a format that this app does not read.",
}

// Other errors reach the user too: a wrong option (a TypeError), or a file
// that the app cannot write.
export function explain(error: unknown): string {
  if (!(error instanceof SshError)) return error instanceof Error ? error.message : String(error)
  switch (error.code) {
    case "unreachable":
      return "There is no connection to this host. Check the host, the port and the network."
    case "timeout":
      return "The server does not answer. Check the host, and that the server is on."
    case "host-key":
      return error.hostKey
        ? `This is not the server that you accepted. Its key is now ${error.hostKey.fingerprint}. ` +
            "The server got a new key, or a different computer answers in its place. " +
            "Ask the person who controls the server before you go on."
        : "The server cannot show the key that you accepted."
    case "algorithms":
      return `This app and the server have no algorithm in common. The server has: ${error.serverAlgorithms?.join(", ")}.`
    case "key":
      return KEY_PROBLEMS[error.keyProblem ?? "format"]
    case "auth":
      return error.authMethods?.length
        ? `The server refused the login. It accepts: ${error.authMethods.join(", ")}.`
        : "The server refused the login."
    case "protocol":
      return "This is not an SSH server, or it does not follow the rules of SSH."
    case "disconnected":
      return "The connection to the server is lost."
    case "refused":
      return `The server refused this. ${error.message}`
  }
}
