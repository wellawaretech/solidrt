// The dev server's proxy relays an upstream response's headers without the
// proxy's own vocabulary: a remote that sends `x-solidrt-*` headers cannot
// speak for the proxy (a network error, a redirect, a final URL, a cache
// state), and the proxy's own report is what the client reads.
import { expect, test } from "flux:test"
import { relayHeaders } from "../src/server/proxy-headers.ts"

test("relayHeaders strips every x-solidrt- header the remote sent", () => {
  let upstream = new Headers({
    "content-type": "text/plain",
    "x-solidrt-proxy-error": "spoofed",
    "x-solidrt-proxy-final-url": "http://evil.test/",
    "x-solidrt-proxy-redirected": "1",
    "x-solidrt-cache": "hit",
    "content-encoding": "gzip",
  })
  let relayed = relayHeaders(upstream, false, "http://real.test/")
  expect(relayed.get("x-solidrt-proxy-error")).toBeNull()
  expect(relayed.get("x-solidrt-cache")).toBeNull()
  expect(relayed.get("content-encoding")).toBeNull()
  expect(relayed.get("x-solidrt-proxy-redirected")).toBe("0")
  expect(relayed.get("x-solidrt-proxy-final-url")).toBe("http://real.test/")
  expect(relayed.get("content-type")).toBe("text/plain")
})
