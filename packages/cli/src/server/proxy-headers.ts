// The headers the dev server's /__proxy__ endpoint answers a dev client
// with: the upstream response's, without any `x-solidrt-*` header a remote
// sent (those are the proxy's own words to the client: a remote must not be
// able to speak them), and the proxy's report of what its fetch did.

// The prefix of every header the proxy and the dev client speak in.
const OWN_PREFIX = "x-solidrt-"

// The upstream headers as the client gets them: no header of the proxy's
// own vocabulary from the remote, no coding (the proxy's fetch decoded the
// body), and the proxy's report: whether a redirect was followed and where
// the response came from.
export function relayHeaders(upstream: Headers, redirected: boolean, finalUrl: string): Headers {
  let headers = new Headers()
  upstream.forEach((value, name) => {
    if (!name.toLowerCase().startsWith(OWN_PREFIX)) headers.append(name, value)
  })
  headers.delete("content-encoding")
  headers.delete("transfer-encoding")
  headers.set("x-solidrt-proxy-redirected", redirected ? "1" : "0")
  headers.set("x-solidrt-proxy-final-url", finalUrl)
  return headers
}
