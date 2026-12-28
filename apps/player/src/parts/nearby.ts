// The dev servers on this network, as `sol run --lan` announces them
// (packages/cli/src/server/announce.ts). Every text in an announcement is
// another machine's, and any machine can announce anything: the texts are
// cut and cleaned for the screen, and nothing connects by itself.
import { browse, type Browser, type Service } from "flux:discovery"

/** The service type of a dev server. */
export const SERVICE_TYPE = "_solidrt._tcp"

/** The most characters of a text from the network: one line of a row. */
const MAX_TEXT = 48

/** What ends a text that is cut. */
const ELLIPSIS = "..."

/** Accents that stack past the most that any script puts on one letter: they
 * would draw over the rows above and below. The first two stay. */
const STACKED_MARKS = /(\p{M}{2})\p{M}+/gu

/** The most servers the list shows: past this it is noise, or an attack. */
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
 * the marks that turn the text direction among them, without stacks of
 * accents, and cut to `MAX_TEXT`. */
export function cleanText(text: string): string {
  let clean = text
    .replace(/[\p{C}\p{Z}]+/gu, " ")
    .replace(STACKED_MARKS, "$1")
    .trim()
  let letters = [...clean]
  if (letters.length <= MAX_TEXT) return clean
  return letters.slice(0, MAX_TEXT - ELLIPSIS.length).join("") + ELLIPSIS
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
 * change, by project, and an empty one when the OS ends the search. Returns
 * the call that ends it. */
export function followServers(onChange: (servers: NearbyServer[]) => void): () => void {
  let stopped = false
  let browser: Browser | null = null
  let follow = async () => {
    // Not `MAX_SERVERS` for the browser: a name that never answers counts
    // there, and would take the place of a server.
    browser = await browse(SERVICE_TYPE)
    if (stopped) return browser.close()
    let show = () => {
      let servers = browser!.services.map(serverOf).filter((server) => server !== null)
      servers.sort((a, b) => a.project.localeCompare(b.project) || a.name.localeCompare(b.name))
      onChange(servers.slice(0, MAX_SERVERS))
    }
    for await (let _ of browser) show()
  }
  follow().catch((e) => {
    if (stopped) return
    // Nobody tells any more when one of them stops.
    onChange([])
    console.warn(`The dev servers on this network cannot be listed: ${e}`)
  })
  return () => {
    stopped = true
    browser?.close()
  }
}
