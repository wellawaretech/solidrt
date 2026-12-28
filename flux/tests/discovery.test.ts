// flux:discovery. The test host keeps discovery in the engine: an
// advertisement is seen by the browsers of the same test, and nothing
// reaches the network. ore's own tests hold the state of a service over
// several interfaces, and the service of the OS.
import { advertise, browse, type Browser, type ServiceEvent } from "flux:discovery"
import { isolate } from "flux:isolate"
import { expect, test } from "flux:test"

const TYPE = "_flux-test._tcp"
const PORT = 4243

// The next `count` events, as "found name:port".
async function take(events: AsyncIterator<ServiceEvent>, count: number): Promise<string[]> {
  let lines = []
  while (lines.length < count) {
    let { value, done } = await events.next()
    if (done) break
    lines.push(`${value.kind} ${value.service.name}:${value.service.port}`)
  }
  return lines
}

function loop(browser: Browser) {
  return browser[Symbol.asyncIterator]()
}

async function nameOf(call: () => Promise<unknown>) {
  try {
    await call()
  } catch (error) {
    return (error as Error).name
  }
  return "no error"
}

test("a browser sees a service whole, and sees it go", async () => {
  let browser = await browse(TYPE)
  expect(browser.services).toEqual([])
  let events = loop(browser)
  let advertisement = await advertise({
    type: TYPE,
    port: PORT,
    name: "Desk",
    txt: { path: "/a=b", flag: "" },
  })
  expect(advertisement.name).toBe("Desk")
  let service = {
    name: "Desk",
    type: TYPE,
    host: "localhost",
    port: PORT,
    addresses: ["127.0.0.1"],
    txt: { path: "/a=b", flag: "" },
  }
  expect(await events.next()).toEqual({ value: { kind: "found", service }, done: false })
  expect(browser.services).toEqual([service])
  await advertisement.close()
  expect(await events.next()).toEqual({ value: { kind: "lost", service }, done: false })
  expect(browser.services).toEqual([])
})

test("a taken name gives the second service another, sorted by name", async () => {
  await advertise({ type: TYPE, port: PORT, name: "Same" })
  let second = await advertise({ type: TYPE, port: PORT + 1, name: "Same" })
  expect(second.name).toBe("Same (2)")
  await advertise({ type: TYPE, port: PORT, name: "First" })
  await advertise({ type: "_other._tcp", port: PORT, name: "Other" })
  let browser = await browse(TYPE)
  expect(browser.services.map((service) => service.name)).toEqual(["First", "Same", "Same (2)"])
})

test("each loop starts with what is there and takes no event from another", async () => {
  let browser = await browse(TYPE)
  let first = loop(browser)
  await advertise({ type: TYPE, port: 1, name: "a" })
  expect(await take(first, 1)).toEqual(["found a:1"])
  let second = loop(browser)
  let b = await advertise({ type: TYPE, port: 2, name: "b" })
  expect(await take(first, 1)).toEqual(["found b:2"])
  expect(await take(second, 2)).toEqual(["found a:1", "found b:2"])
  // A service that came and went between two reads was never there.
  let c = await advertise({ type: TYPE, port: 3, name: "c" })
  await c.close()
  await b.close()
  expect(await take(first, 1)).toEqual(["lost b:2"])
})

test("close ends every loop, and a loop that breaks leaves the browser open", async () => {
  let browser = await browse(TYPE)
  await advertise({ type: TYPE, port: PORT, name: "a" })
  for await (let { service } of browser) {
    expect(service.name).toBe("a")
    break
  }
  expect(browser.services.length).toBe(1)
  let kinds: string[] = []
  let looped = (async () => {
    for await (let { kind } of browser) {
      kinds.push(kind)
      browser.close()
    }
  })()
  await looped
  expect(kinds).toEqual(["found"])
  expect(browser.services).toEqual([])
  expect(await loop(browser).next()).toEqual({ value: undefined, done: true })
  browser.close()
})

test("closed and close give one promise each, and closed waits for close", async () => {
  let advertisement = await advertise({ type: TYPE, port: PORT })
  expect(advertisement.closed).toBe(advertisement.closed)
  let ended = false
  let closed = advertisement.closed.then(() => (ended = true))
  await Promise.resolve()
  expect(ended).toBe(false)
  let closing = advertisement.close()
  expect(advertisement.close()).toBe(closing)
  expect(await closing).toBe(undefined)
  await closed
  expect(ended).toBe(true)
})

test("onRename gives back what removes the callback, and takes only a function", async () => {
  let advertisement = await advertise({ type: TYPE, port: PORT })
  let remove = advertisement.onRename(() => {})
  remove()
  remove()
  // @ts-expect-error: no function
  expect(() => advertisement.onRename("name")).toThrow(TypeError)
})

test("a name over maxServices waits until another goes", async () => {
  let services = []
  for (let name of ["a", "b", "c", "d"]) {
    services.push(await advertise({ type: TYPE, port: PORT, name }))
  }
  let [a, , c] = services
  let browser = await browse(TYPE, { maxServices: 2 })
  let names = () => browser.services.map((service) => service.name)
  expect(names()).toEqual(["a", "b"])
  // One that goes while it waits is not taken in later.
  await c!.close()
  expect(names()).toEqual(["a", "b"])
  await a!.close()
  expect(names()).toEqual(["b", "d"])
})

test("a key of txt from outside is an own field", async () => {
  await advertise({ type: TYPE, port: PORT, txt: { ["__proto__"]: "x" } })
  let browser = await browse(TYPE)
  expect(Object.keys(browser.services[0]!.txt)).toEqual(["__proto__"])
})

test("wrong arguments throw a TypeError that names them", () => {
  let good = { type: TYPE, port: PORT }
  let wrong: [object, string][] = [
    [{ port: PORT }, "advertise: type must be a string"],
    [{ type: TYPE }, "advertise: port must be a whole number from 1 to 65535"],
    [{ ...good, type: "flux-test" }, 'the type "flux-test" must be like "_mygame._tcp"'],
    [{ ...good, port: 0 }, "the port must be 1 to 65535"],
    [{ ...good, port: 65536 }, "port must be a whole number"],
    [{ ...good, port: 1.5 }, "port must be a whole number"],
    [{ ...good, port: NaN }, "port must be a whole number"],
    [{ ...good, name: "" }, "the name must be 1 to 63 bytes"],
    [{ ...good, name: "\u00e9".repeat(32) }, "the name must be 1 to 63 bytes"],
    [{ ...good, name: 5 }, "name must be a string"],
    [{ ...good, txt: "a=b" }, "txt must be an object"],
    [{ ...good, txt: { a: 1 } }, "txt.a must be a string"],
    [{ ...good, txt: { "a=b": "c" } }, 'the txt key "a=b"'],
    [{ ...good, txt: { a: "x".repeat(254) } }, "over the 255 that fit"],
    [{ ...good, timeoutMs: -1 }, "timeoutMs must be a positive integer or Infinity"],
  ]
  for (let [options, message] of wrong) {
    let call = () => advertise(options as Parameters<typeof advertise>[0])
    expect(call).toThrow(TypeError)
    expect(call).toThrow(message)
  }
  // @ts-expect-error: no type
  expect(() => browse()).toThrow(TypeError)
  expect(() => browse("_flux-test._tcp.local")).toThrow(TypeError)
  expect(() => browse(TYPE, { maxServices: 0 })).toThrow(TypeError)
  expect(() => browse(TYPE, { timeoutMs: NaN })).toThrow(TypeError)
})

test("a member called on something else throws a TypeError", async () => {
  let browser = await browse(TYPE)
  let advertisement = await advertise({ type: TYPE, port: PORT })
  expect(() => Reflect.get(Object.getPrototypeOf(browser), "services", {})).toThrow(TypeError)
  expect(() => advertisement.close.call({} as never)).toThrow(TypeError)
})

test("an isolate of a test stays off the network too, in a network of its own", async () => {
  await advertise({ type: TYPE, port: PORT, name: "Parent" })
  let worker = isolate<{ names(type: string): Promise<string[]> }>("discovery-worker")
  expect(await worker.names(TYPE)).toEqual(["Child"])
  expect(await nameOf(() => worker.names("wrong"))).not.toBe("no error")
  worker.terminate()
})
