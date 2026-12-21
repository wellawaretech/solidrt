import * as cache from "./cache"
import { relayHeaders } from "./proxy-headers"

// The /__proxy__ endpoint: forward a request to the URL in X-SolidRT-Proxy-Url,
// buffering the upstream response, with the opt-in sqlite cache in front.
// The client's redirect mode comes in X-SolidRT-Proxy-Redirect; the answer
// says whether a redirect was followed (X-SolidRT-Proxy-Redirected) and where
// the response came from (X-SolidRT-Proxy-Final-Url), and carries a network
// error of the upstream fetch as X-SolidRT-Proxy-Error, so the client's fetch
// resolves and rejects as a direct one would.

const REDIRECT_MODES = ["follow", "error", "manual"]

function headersToObject(h: Headers): Record<string, string> {
  let out: Record<string, string> = {}
  h.forEach((v, k) => {
    out[k] = v
  })
  return out
}

export async function handleProxy(req: Request): Promise<Response> {
  let target = req.headers.get("x-solidrt-proxy-url")
  if (!target) {
    return new Response("Missing X-SolidRT-Proxy-Url", { status: 400 })
  }

  let redirect = req.headers.get("x-solidrt-proxy-redirect") ?? "follow"
  if (!REDIRECT_MODES.includes(redirect)) redirect = "follow"

  let forwardHeaders = new Headers(req.headers)
  forwardHeaders.delete("host")
  forwardHeaders.delete("x-solidrt-proxy-url")
  forwardHeaders.delete("x-solidrt-proxy-redirect")
  forwardHeaders.delete("x-solidrt-cache")
  forwardHeaders.delete("content-length")

  let cacheStatus: cache.Decision = "skip"
  let cacheable = !cache.shouldConsider(req.method, req.headers).skip
  let bypass = cacheable && cache.isBypass(req.headers)

  if (cacheable && !bypass) {
    let hit = await cache.get(req.method, target)
    if (hit) {
      console.log(`[cli] proxy ${req.method} ${target} [cache hit]`)
      let respHeaders = new Headers(hit.headers)
      respHeaders.set("x-solidrt-cache", "hit")
      return new Response(hit.body, { status: hit.status, headers: respHeaders })
    }
  }

  let hasBody = req.method !== "GET" && req.method !== "HEAD"
  if (cacheable) {
    cacheStatus = bypass ? "bypass" : "miss"
    console.log(`[cli] proxy ${req.method} ${target} [${cacheStatus}]`)
  } else {
    console.log(`[cli] proxy ${req.method} ${target}`)
  }

  try {
    let upstream = await fetch(target, {
      method: req.method,
      headers: forwardHeaders,
      body: hasBody ? await req.bytes() : undefined,
      redirect: redirect as "follow" | "error" | "manual",
    })
    let respHeaders = relayHeaders(upstream.headers, upstream.redirected, upstream.url || target)

    let bodyBytes = await upstream.bytes()
    if (cacheable) {
      await cache.put(req.method, target, upstream.status, headersToObject(respHeaders), bodyBytes)
      respHeaders.set("x-solidrt-cache", cacheStatus)
    }
    return new Response(bodyBytes, {
      status: upstream.status,
      statusText: upstream.statusText,
      headers: respHeaders,
    })
  } catch (e) {
    console.log(`[cli] proxy error ${target}: ${String(e)}`)
    return new Response(`Proxy error: ${String(e)}`, {
      status: 502,
      headers: { "x-solidrt-proxy-error": encodeURIComponent(String(e)) },
    })
  }
}
