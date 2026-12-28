// The isolate of flux/tests/discovery.test.ts: what a second engine of the
// app sees.
import { advertise, browse } from "flux:discovery"

export async function names(type) {
  await advertise({ type, port: 1, name: "Child" })
  let browser = await browse(type)
  return browser.services.map((service) => service.name)
}
