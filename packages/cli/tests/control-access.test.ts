// Who the control API answers (src/server/control-access.ts): the rule by
// peer, and a real server that refuses a peer which is not on this machine.
// That peer is a tunnel client: the one a test can be without a second
// machine.
import { expect, test } from "flux:test"
import { interfaces } from "flux:net"
import type { SocketAddress } from "flux:http"
import type { NetInterface } from "flux:net"
import { Endpoint } from "flux:p2p"
import { controlRefusal } from "../src/server/control-access.ts"
import { TUNNEL_PROTOCOL } from "../src/server/tunnel.ts"
import { BUNDLED, cleanUp, fixture, startServer, type DevServer } from "./dev-server-harness.ts"

const OWN_IP = "192.0.2.10"
const OWN_IP6 = "2001:db8::10"
const OTHER_IP = "192.0.2.20"

/** This machine, as the rule reads it: one interface. */
function own(): NetInterface[] {
  return [
    {
      name: "lan0",
      mac: null,
      up: true,
      default: true,
      loopback: false,
      multicast: true,
      addresses: [
        { ip: OWN_IP, prefix: 24, family: "v4" },
        { ip: OWN_IP6, prefix: 64, family: "v6" },
      ],
    },
  ]
}

function peer(address: string, family: SocketAddress["family"] = "IPv4"): SocketAddress {
  return { address, port: 50000, family }
}

test("this machine is answered, over the loopback and over an address of its own", () => {
  for (let lanControl of [false, true]) {
    expect(controlRefusal(peer("127.0.0.1"), own, lanControl)).toBe(null)
    expect(controlRefusal(peer("::1", "IPv6"), own, lanControl)).toBe(null)
    expect(controlRefusal(peer(OWN_IP), own, lanControl)).toBe(null)
    expect(controlRefusal(peer(OWN_IP6, "IPv6"), own, lanControl)).toBe(null)
  }
})

test("another machine is answered with --lan-control only", () => {
  expect(controlRefusal(peer(OTHER_IP), own, false)).toContain("--lan-control")
  expect(controlRefusal(peer(OTHER_IP), own, true)).toBe(null)
})

test("a tunnel peer and an unknown one are never answered", () => {
  for (let lanControl of [false, true]) {
    expect(controlRefusal(peer("127.0.0.1", "p2p"), own, lanControl)).toContain("this computer only")
    expect(controlRefusal(null, own, lanControl)).toContain("this computer only")
  }
})

/** The tunnel ticket the server printed. */
function ticketOf(server: DevServer): string {
  let label = "Tunnel ticket: "
  let line = server.output.find((text) => text.includes(label))
  if (line === undefined) throw new Error(`No ticket:\n${server.output.join("\n")}`)
  return line.slice(line.indexOf(label) + label.length).trim()
}

/** The head and body of `method path` over the tunnel. */
async function overTunnel(client: Endpoint, ticket: string, method: string, path: string): Promise<string> {
  let stream = await client.connect(ticket, TUNNEL_PROTOCOL)
  let writer = stream.writable.getWriter()
  await writer.write(`${method} ${path} HTTP/1.1\r\nHost: tunnel\r\nContent-Length: 0\r\nConnection: close\r\n\r\n`)
  let answer = ""
  let decoder = new TextDecoder()
  for await (let chunk of stream.readable) answer += decoder.decode(chunk, { stream: true })
  stream.close()
  return answer
}

test("a server refuses a peer's shutdown, serves it the app, and answers this machine", async () => {
  let { entry } = await fixture()
  let server = await startServer("control-access", ["server", entry, "--file", "--lan", "--lan-control", "--no-discovery", "--tunnel"], BUNDLED)
  let client = await Endpoint.create()
  try {
    let refused = await overTunnel(client, ticketOf(server), "POST", "/__control__/shutdown")
    expect(refused).toContain("HTTP/1.1 403")
    expect(refused).toContain("this computer only")
    // The same peer reaches the routes a client needs.
    expect(await overTunnel(client, ticketOf(server), "GET", "/index.tsx")).toContain("HTTP/1.1 200")

    // Still up, for the loopback and for each address of this machine.
    let addresses = interfaces()
      .filter((iface) => iface.up)
      .flatMap((iface) => iface.addresses)
      .filter((address) => address.family === "v4")
      .map((address) => address.ip)
    expect(addresses).toContain("127.0.0.1")
    for (let address of addresses) {
      let response = await fetch(`http://${address}:${server.port}/__control__/clients`)
      expect([address, response.status]).toEqual([address, 200])
    }
  } finally {
    await client.close()
    await cleanUp(server)
  }
})
