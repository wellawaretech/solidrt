// The dev servers on this network, as `sol run --lan` announces them
// (packages/cli/src/server/announce.ts). Every text in an announcement is
// another machine's, and any machine can announce anything: the texts are
// cut and cleaned for the screen, and nothing connects by itself.
import { browse, type Browser, type Service } from "flux:discovery"

/** The service type of a dev server. */
export const SERVICE_TYPE = "_solidrt._tcp"

/** The most characters of a text from the network: one line of a row. */
const MAX_TEXT = 48

/** The most servers the list holds: past this it is noise, or an attack. */
const MAX_SERVERS = 32

export type NearbyServer = {
  /** The name of the service: its key in the list. */
  name: string
  project: string
  computer: string
  /** What a press dials, `host:port`. */
  address: string
}

/** A text from the network as one short line: without control characters,
 * the marks that turn the text direction among them, and cut to `MAX_TEXT`. */
export function cleanText(text: string): string {
  let clean = text.replace(/[\p{C}\p{Z}]+/gu, " ").trim()
  let letters = [...clean]
  return letters.length > MAX_TEXT ? letters.slice(0, MAX_TEXT - 3).join("") + "..." : clean
}

/** What the list shows for `service`; null when it has no address to dial:
 * a link-local one holds for one interface, which an address cannot say. */
export function serverOf(service: Service): NearbyServer | null {
  let ip = service.addresses.find((address) => !address.includes("%"))
  if (ip === undefined) return null
  return {
    name: service.name,
    project: cleanText(service.txt.project ?? "") || "Dev server",
    computer: cleanText(service.name),
    address: `${ip.includes(":") ? `[${ip}]` : ip}:${service.port}`,
  }
}

/** Follow the servers on the network: `onChange` gets the whole list at each
 * change, by project. Returns the call that ends it. */
export function followServers(onChange: (servers: NearbyServer[]) => void): () => void {
  let stopped = false
  let browser: Browser | null = null
  let follow = async () => {
    browser = await browse(SERVICE_TYPE, { maxServices: MAX_SERVERS })
    if (stopped) return browser.close()
    let show = () => {
      let servers = browser!.services.map(serverOf).filter((server) => server !== null)
      servers.sort((a, b) => a.project.localeCompare(b.project) || a.name.localeCompare(b.name))
      onChange(servers)
    }
    for await (let _ of browser) show()
  }
  follow().catch((e) => {
    if (!stopped) console.warn(`The dev servers on this network cannot be listed: ${e}`)
  })
  return () => {
    stopped = true
    browser?.close()
  }
}
