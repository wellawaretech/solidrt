// What the app keeps in its storage: the server of the last login, the keys
// of the servers that the user accepted, and the key of the app itself.
import { file } from "flux:fs"
import { generateKey, parsePrivateKey, type HostKeyPin, type KeyInfo } from "flux:ssh"

export type Server = { host: string; port: number; username: string }

let serverFile = file("server.json")
let hostKeysFile = file("host-keys.json")
let keyFile = file("id_ed25519")

// The start value is an address that no host has (RFC 5737): Connect then
// shows what the app says for a host that does not answer.
const FIRST_SERVER: Server = { host: "192.0.2.1", port: 22, username: "user" }

/** The server of the last login, as it was when the app started. */
export let lastServer: Server = (await serverFile.exists()) ? await serverFile.json() : FIRST_SERVER

export function saveServer(server: Server) {
  return serverFile.write(JSON.stringify(server))
}

let hostKeys: Record<string, HostKeyPin> = (await hostKeysFile.exists())
  ? await hostKeysFile.json()
  : {}

let nameOf = (server: Server) => `[${server.host}]:${server.port}`

export function hostKeyOf(server: Server): HostKeyPin | undefined {
  return hostKeys[nameOf(server)]
}

// The type goes with the fingerprint. A server can have several keys, and
// with the type it shows the same one each time.
export function saveHostKey(server: Server, { type, fingerprint }: HostKeyPin) {
  hostKeys[nameOf(server)] = { type, fingerprint }
  return hostKeysFile.write(JSON.stringify(hostKeys))
}

export function forgetHostKey(server: Server) {
  delete hostKeys[nameOf(server)]
  return hostKeysFile.write(JSON.stringify(hostKeys))
}

export type OwnKey = KeyInfo & { privateKey: string }

// The key of the app, made at the first start. Only the user that the app
// runs as can read the file (`private`), and the key never leaves the
// device: a server gets the public half.
async function loadKey(): Promise<OwnKey> {
  if (await keyFile.exists()) {
    let privateKey = await keyFile.text()
    return { ...(await parsePrivateKey(privateKey)), privateKey }
  }
  let key = generateKey({ comment: "ssh-example" })
  await keyFile.write(key.privateKey, { private: true, atomic: true })
  return key
}

let ownKey: Promise<OwnKey> | undefined

export function getOwnKey(): Promise<OwnKey> {
  return (ownKey ??= loadKey())
}
