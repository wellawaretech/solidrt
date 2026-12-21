// HTTP-backed fetch implementation that routes through the cli's dev server
// (--proxy-http). Global fetch is rewritten to call the cli's /__proxy__
// endpoint with the original URL in the X-SolidRT-Proxy-Url header; the cli
// forwards the request and relays the response (with its sqlite cache in
// front).
//
// A file proxy (--proxy-files, whole flux:fs module override) lived here
// until 2026-07-21; the assets pipeline in the version store replaced it.

use flux::rquickjs::{function::Opt, Ctx, Function, JsLifetime, Value};
use flux::{fetch_through, FetchParts};
use forge::fetch::{send, Client, RedirectMode, ResponseData};

/// The request header naming the URL the dev server fetches.
const PROXY_URL_HEADER: &str = "x-solidrt-proxy-url";
/// The request header naming the request's redirect mode.
const PROXY_REDIRECT_HEADER: &str = "x-solidrt-proxy-redirect";
/// The response header saying the dev server followed a redirect ("1").
const PROXY_REDIRECTED_HEADER: &str = "x-solidrt-proxy-redirected";
/// The response header naming the URL the response came from.
const PROXY_FINAL_URL_HEADER: &str = "x-solidrt-proxy-final-url";
/// The response header carrying the dev server's network error (its fetch
/// rejected), percent-encoded, on the proxy's own 502.
const PROXY_ERROR_HEADER: &str = "x-solidrt-proxy-error";
/// The status the proxy answers its network error with; the error header
/// counts on that answer only (the proxy strips every `x-solidrt-*` header
/// a remote sends, and this is the second guard).
const PROXY_ERROR_STATUS: u16 = 502;

#[derive(Clone, JsLifetime)]
struct ProxyState {
  #[qjs(skip_trace)]
  client: Client,
  /// The dev server's `/__proxy__` endpoint.
  #[qjs(skip_trace)]
  proxy_url: String,
}

pub fn install_proxy_state(ctx: Ctx<'_>, dev_server: String) {
  let client = Client::new("lattice-go-proxy").expect("build proxy http client");
  let proxy_url = format!("http://{dev_server}/__proxy__");
  ctx.store_userdata(ProxyState { client, proxy_url }).expect("store proxy state");
  let fetch_fn = Function::new(ctx.clone(), proxy_fetch).expect("create proxy fetch");
  ctx.globals().set("fetch", fetch_fn).expect("override fetch global");

  log::info!("[sgo] Installed http proxy -> http://{dev_server}/");
}

/// `fetch(input, init)` through the dev server, by flux's own `fetch` path
/// (`fetch_through`): the same `Request`, the same rejections, the signal
/// aborting the proxied request and erroring its body. The redirect mode
/// travels to the dev server, which follows redirects with it and reports
/// whether it did and where the response came from. `cache`, `slot` and
/// `client` have no effect here (packages/flux-types `fetch.d.ts`).
fn proxy_fetch<'js>(
  ctx: Ctx<'js>,
  input: Opt<Value<'js>>,
  init: Opt<Value<'js>>,
) -> flux::rquickjs::Result<Value<'js>> {
  let state = ctx.userdata::<ProxyState>().expect("proxy state").clone();
  fetch_through(&ctx, input.0, init.0, move |parts: FetchParts| async move {
    let mut headers = parts.headers;
    headers.push((PROXY_URL_HEADER.to_string(), parts.url.clone()));
    headers.push((PROXY_REDIRECT_HEADER.to_string(), redirect_name(parts.redirect).to_string()));
    // No per-host limit here: every app fetch goes to the one dev server,
    // and a limit belongs to the real host, which the dev server reaches
    // with its own fetch.
    let data = send(&state.client, &parts.method, &state.proxy_url, headers, parts.body).await?;
    relayed(data, parts.url).map_err(Into::into)
  })
}

/// The redirect mode as the dev server's fetch names it.
fn redirect_name(mode: RedirectMode) -> &'static str {
  match mode {
    RedirectMode::Follow => "follow",
    RedirectMode::Error => "error",
    RedirectMode::Manual => "manual",
  }
}

/// The dev server's answer as the app's response: its network error as
/// one, `redirected` and `url` from its report, its own headers gone.
pub(crate) fn relayed(mut data: ResponseData, requested: String) -> Result<ResponseData, String> {
  let take = |headers: &mut Vec<(String, String)>, name: &str| {
    let at = headers.iter().position(|(key, _)| key.eq_ignore_ascii_case(name))?;
    Some(headers.remove(at).1)
  };
  let error = take(&mut data.headers, PROXY_ERROR_HEADER);
  if let Some(error) = error.filter(|_| data.status == PROXY_ERROR_STATUS) {
    let decoded = forge::url::parse_query(format!("m={error}").as_bytes()).into_iter().next().map(|(_, m)| m);
    return Err(decoded.unwrap_or(error));
  }
  data.redirected = take(&mut data.headers, PROXY_REDIRECTED_HEADER).as_deref() == Some("1");
  data.url = take(&mut data.headers, PROXY_FINAL_URL_HEADER).unwrap_or(requested);
  Ok(data)
}
