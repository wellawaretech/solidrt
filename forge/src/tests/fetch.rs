use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::time::Instant;

use super::TempDir;
use crate::cache::Cache;
use crate::fetch::{
  cached_meta, decoding_of, do_fetch, do_fetch_cached, next_hop, parse_host_key, CacheMode, Client, ContentCoding,
  Decoding, FetchError, FetchRequest, Hop, HostLimits, RedirectMode, RequestBody, ResponseData, CONTENT_CODINGS_MAX,
  REDIRECT_MAX,
};
use crate::stream::ByteStream;

/// The permit (`None` for an HTTP/2 host) if `acquire` returns within `ms`.
async fn acquires_within(
  limits: &HostLimits,
  host: &str,
  ms: u64,
) -> Option<Option<tokio::sync::OwnedSemaphorePermit>> {
  tokio::time::timeout(Duration::from_millis(ms), limits.acquire(host)).await.ok()
}

#[tokio::test]
async fn per_host_limit_blocks_and_releases() {
  let limits = HostLimits::new(2);
  let p1 = limits.acquire("a:80").await;
  let _p2 = limits.acquire("a:80").await;

  // Third slot on the same host waits...
  assert!(acquires_within(&limits, "a:80", 50).await.is_none());
  // ...while another host is unaffected.
  assert!(acquires_within(&limits, "b:80", 50).await.is_some());

  // Dropping a permit frees the slot.
  drop(p1);
  assert!(acquires_within(&limits, "a:80", 1000).await.is_some());
}

#[tokio::test]
async fn cooldown_pauses_host_until_expiry() {
  let limits = HostLimits::new(2);
  limits.cooldown("a:80", Duration::from_millis(300));

  // The cooled-down host holds acquire back...
  assert!(acquires_within(&limits, "a:80", 50).await.is_none());
  // ...while another host is unaffected...
  assert!(acquires_within(&limits, "b:80", 50).await.is_some());
  // ...and the pause lifts once the cooldown expires.
  assert!(acquires_within(&limits, "a:80", 1000).await.is_some());
}

#[tokio::test]
async fn cooldown_extends_never_shortens() {
  let limits = HostLimits::new(1);
  limits.cooldown("a:80", Duration::from_millis(400));
  limits.cooldown("a:80", Duration::from_millis(10));
  assert!(acquires_within(&limits, "a:80", 100).await.is_none());
}

#[tokio::test]
async fn http2_host_skips_the_cap_but_not_the_cooldown() {
  let limits = HostLimits::new(1);
  let _p1 = limits.acquire("a:443").await;
  assert!(acquires_within(&limits, "a:443", 50).await.is_none());

  // A host recorded as HTTP/2 takes no slot, however many are in flight...
  limits.record("a:443", true);
  assert!(matches!(acquires_within(&limits, "a:443", 50).await, Some(None)));
  assert!(matches!(acquires_within(&limits, "a:443", 50).await, Some(None)));

  // ...but still waits out a cooldown...
  limits.cooldown("a:443", Duration::from_millis(300));
  assert!(acquires_within(&limits, "a:443", 50).await.is_none());
  assert!(acquires_within(&limits, "a:443", 1000).await.is_some());

  // ...and is capped again once a response comes back over HTTP/1.1.
  limits.record("a:443", false);
  assert!(acquires_within(&limits, "a:443", 50).await.is_none());
}

#[test]
fn host_limits_are_send_and_sync() {
  fn assert_sync<T: Send + Sync>() {}
  assert_sync::<HostLimits>();
}

// The test body runs on the runtime's own thread and spawned tasks on its
// workers, so the slot is held on one thread and waited for on another.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tasks_on_other_threads_share_one_cap() {
  let limits = Arc::new(HostLimits::new(1));
  let held = limits.acquire("a:80").await;

  let other = limits.clone();
  let blocked = tokio::spawn(async move { acquires_within(&other, "a:80", 50).await.is_none() });
  assert!(blocked.await.expect("the blocked task runs"));

  let other = limits.clone();
  let waiter = tokio::spawn(async move { acquires_within(&other, "a:80", 1000).await.is_some() });
  drop(held);
  assert!(waiter.await.expect("the waiting task runs"));
}

// --- the settable cap ---

#[tokio::test]
async fn a_raised_cap_releases_a_waiter_at_once() {
  let limits = HostLimits::new(1);
  let _held = limits.acquire("a:80").await;
  let waiter = limits.acquire("a:80");
  tokio::pin!(waiter);
  assert!(tokio::time::timeout(Duration::from_millis(50), &mut waiter).await.is_err(), "capped at 1");
  limits.set_limit(None, Some(2));
  let second = tokio::time::timeout(Duration::from_millis(50), &mut waiter).await.expect("released by the raise");
  assert!(second.is_some(), "the waiter holds a slot");
}

#[tokio::test]
async fn a_lowered_cap_applies_as_slots_free() {
  let limits = HostLimits::new(3);
  let first = limits.acquire("a:80").await;
  let second = limits.acquire("a:80").await;
  // Two open, one free: the free one is forgotten at once, one more is owed.
  limits.set_limit(None, Some(1));
  assert_eq!(limits.limit(None), Some(1));
  let third = limits.acquire("a:80");
  tokio::pin!(third);
  assert!(tokio::time::timeout(Duration::from_millis(50), &mut third).await.is_err(), "two open, cap 1");
  drop(first);
  assert!(tokio::time::timeout(Duration::from_millis(50), &mut third).await.is_err(), "one open, cap 1");
  drop(second);
  let third = tokio::time::timeout(Duration::from_millis(1000), &mut third).await.expect("none open");
  assert!(third.is_some());
  // The cap holds from then on.
  assert!(acquires_within(&limits, "a:80", 50).await.is_none());
}

#[tokio::test]
async fn an_unlimited_host_takes_no_slot() {
  let limits = HostLimits::new(1);
  let _held = limits.acquire("a:80").await;
  let waiter = limits.acquire("a:80");
  tokio::pin!(waiter);
  assert!(tokio::time::timeout(Duration::from_millis(50), &mut waiter).await.is_err());
  limits.set_limit(Some("a:80"), None);
  assert_eq!(limits.limit(Some("a:80")), None);
  // The waiter goes at once, with no slot, and so does every later acquire.
  let waited = tokio::time::timeout(Duration::from_millis(50), &mut waiter).await.expect("freed by unlimited");
  assert!(waited.is_none());
  assert!(matches!(acquires_within(&limits, "a:80", 50).await, Some(None)));
  // A finite cap again starts afresh: the slot held since does not count.
  limits.set_limit(Some("a:80"), Some(1));
  let fresh = acquires_within(&limits, "a:80", 50).await.expect("a fresh pool");
  assert!(fresh.is_some());
  assert!(acquires_within(&limits, "a:80", 50).await.is_none());
}

#[tokio::test]
async fn a_host_override_sits_beside_the_default() {
  let limits = HostLimits::new(1);
  assert_eq!(limits.limit(None), Some(1));
  assert_eq!(limits.limit(Some("a:80")), Some(1), "an unseen host reads the default");
  limits.set_limit(Some("a:80"), Some(2));
  let _a1 = limits.acquire("a:80").await;
  assert!(acquires_within(&limits, "a:80", 50).await.is_some(), "the override's second slot");
  let _b1 = limits.acquire("b:80").await;
  assert!(acquires_within(&limits, "b:80", 50).await.is_none(), "the default's one slot");

  // A new default reaches hosts seen and unseen, but not the override.
  limits.set_limit(None, Some(3));
  assert_eq!(limits.limit(Some("a:80")), Some(2));
  assert_eq!(limits.limit(Some("b:80")), Some(3));
  assert_eq!(limits.limit(Some("c:80")), Some(3));
  assert!(acquires_within(&limits, "b:80", 50).await.is_some());
  let _c = [limits.acquire("c:80").await, limits.acquire("c:80").await, limits.acquire("c:80").await];
  assert!(acquires_within(&limits, "c:80", 50).await.is_none());
  limits.set_limit(None, None);
  assert_eq!(limits.limit(None), None);
  assert_eq!(limits.limit(Some("a:80")), Some(2));
}

#[test]
fn host_keys_parse_from_urls_and_keys() {
  assert_eq!(parse_host_key("https://Example.com/x?y").as_deref(), Some("example.com:443"));
  assert_eq!(parse_host_key("http://127.0.0.1:8080").as_deref(), Some("127.0.0.1:8080"));
  assert_eq!(parse_host_key("Example.com:443").as_deref(), Some("example.com:443"));
  assert_eq!(parse_host_key("[::1]:80").as_deref(), Some("[::1]:80"));
  assert_eq!(parse_host_key("example.com"), None, "a key names its port");
  assert_eq!(parse_host_key("example.com:http"), None);
  assert_eq!(parse_host_key("example.com:80/x"), None);
  assert_eq!(parse_host_key("user@example.com:80"), None);
  assert_eq!(parse_host_key(""), None);
}

#[test]
fn cached_meta_reads_fetch_meta() {
  let meta = br#"{"status":200,"status_text":"OK","url":"https://host/img.jpg","headers":[["content-type","image/JPEG; charset=binary"]]}"#;
  let decoded = cached_meta(meta).expect("decodes");
  assert_eq!(decoded.url, "https://host/img.jpg");
  assert_eq!(decoded.content_type.as_deref(), Some("image/jpeg"));

  let no_type = br#"{"status":200,"status_text":"OK","url":"https://host/x","headers":[]}"#;
  assert_eq!(cached_meta(no_type).expect("decodes").content_type, None);
  let not_a_type =
    br#"{"status":200,"status_text":"OK","url":"https://host/x","headers":[["content-type","nonsense"]]}"#;
  assert_eq!(cached_meta(not_a_type).expect("decodes").content_type, None);
  assert!(cached_meta(b"not a fetch meta blob").is_none());
}

// --- 429 retry, end to end against a scripted server ---

const TOO_MANY: &str =
  "HTTP/1.1 429 Too Many Requests\r\nretry-after: 0\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
const TOO_MANY_SOON: &str =
  "HTTP/1.1 429 Too Many Requests\r\nretry-after: 1\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
const TOO_MANY_LATER: &str =
  "HTTP/1.1 429 Too Many Requests\r\nretry-after: 3600\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
const OK: &str = "HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok";

/// A test's directory, and the cache directory in it, which the cache
/// creates on its first write. The directory goes when the guard is dropped.
fn temp_dir(name: &str) -> (TempDir, PathBuf) {
  let tmp = TempDir::new(&format!("fetch-{name}"));
  let dir = tmp.join("cache");
  (tmp, dir)
}

/// Serve the canned responses one connection each (`connection: close` keeps
/// reqwest from reusing sockets), counting the requests actually received.
async fn scripted_server(responses: Vec<&'static str>) -> (std::net::SocketAddr, Arc<AtomicUsize>) {
  let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind test server");
  let addr = listener.local_addr().expect("test server addr");
  let hits = Arc::new(AtomicUsize::new(0));
  let count = hits.clone();
  tokio::spawn(async move {
    for resp in responses {
      let Ok((mut sock, _)) = listener.accept().await else { return };
      let mut buf = [0u8; 1024];
      let _ = sock.read(&mut buf).await;
      count.fetch_add(1, Ordering::SeqCst);
      let _ = sock.write_all(resp.as_bytes()).await;
    }
  });
  (addr, hits)
}

/// A request with no headers and no body, following redirects.
fn request(method: &str, url: &str) -> FetchRequest {
  FetchRequest {
    method: method.to_string(),
    url: url.to_string(),
    headers: vec![],
    body: None,
    redirect: RedirectMode::Follow,
  }
}

fn test_client() -> Client {
  Client::new("forge-test").expect("build client")
}

/// The response, and the guard of its cache's directory: held while the
/// body may still be stored.
async fn fetch_asset(url: &str, cache_dir: &str) -> (TempDir, ResponseData) {
  let (tmp, dir) = temp_dir(cache_dir);
  let cache = Rc::new(Cache::new(dir, 1024 * 1024));
  let limits = HostLimits::new(2);
  let response = do_fetch_cached(&test_client(), &limits, true, request("GET", url), cache, CacheMode::ForceCache)
    .await
    .expect("fetch");
  (tmp, response)
}

/// Read a body to its end.
async fn drain(mut body: ByteStream) {
  while std::future::poll_fn(|cx| body.as_mut().poll_next(cx)).await.is_some() {}
}

#[tokio::test]
async fn retries_after_429() {
  let (addr, hits) = scripted_server(vec![TOO_MANY, OK]).await;
  let (_cache_dir, resp) = fetch_asset(&format!("http://{addr}/img"), "retry").await;
  assert_eq!(resp.status, 200);
  assert_eq!(hits.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn retry_limit_bounds_attempts() {
  let (addr, hits) = scripted_server(vec![TOO_MANY; 8]).await;
  let (_cache_dir, resp) = fetch_asset(&format!("http://{addr}/img"), "retry-limit").await;
  assert_eq!(resp.status, 429);
  // The initial request plus RETRY_LIMIT retries.
  assert_eq!(hits.load(Ordering::SeqCst), 4);
}

#[tokio::test]
async fn distant_retry_after_gives_up() {
  let (addr, hits) = scripted_server(vec![TOO_MANY_LATER, OK]).await;
  let (_cache_dir, resp) = fetch_asset(&format!("http://{addr}/img"), "retry-later").await;
  assert_eq!(resp.status, 429);
  assert_eq!(hits.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn plain_get_retries_after_429() {
  let (addr, hits) = scripted_server(vec![TOO_MANY, OK]).await;
  let limits = HostLimits::new(2);
  let resp =
    do_fetch(&test_client(), &limits, true, request("GET", &format!("http://{addr}/api"))).await.expect("fetch");
  assert_eq!(resp.status, 200);
  assert_eq!(hits.load(Ordering::SeqCst), 2);
}

// --- the per-host cap on plain fetches ---

#[tokio::test]
async fn plain_fetches_beyond_the_cap_queue() {
  let (addr, hits) = scripted_server(vec![OK; 4]).await;
  let url = format!("http://{addr}/api");
  let client = test_client();
  let limits = HostLimits::new(2);
  let get = || do_fetch(&client, &limits, true, request("GET", &url));

  // Two responses whose bodies are not read yet hold both slots...
  let first = get().await.expect("first fetch");
  let second = get().await.expect("second fetch");
  // ...so a third waits and never reaches the server.
  assert!(tokio::time::timeout(Duration::from_millis(200), get()).await.is_err());
  assert_eq!(hits.load(Ordering::SeqCst), 2);

  // A body read to its end frees its slot...
  drain(first.body).await;
  let third = tokio::time::timeout(Duration::from_secs(5), get()).await.expect("slot freed by body end");
  assert_eq!(third.expect("third fetch").status, 200);

  // ...and so does a body its consumer drops (the third's slot is taken).
  drop(second);
  let fourth = tokio::time::timeout(Duration::from_secs(5), get()).await.expect("slot freed by drop");
  assert_eq!(fourth.expect("fourth fetch").status, 200);
  assert_eq!(hits.load(Ordering::SeqCst), 4);
}

#[tokio::test]
async fn a_fetch_without_a_slot_skips_the_cap_not_the_cooldown() {
  let (addr, hits) = scripted_server(vec![OK; 3]).await;
  let url = format!("http://{addr}/api");
  let client = test_client();
  let limits = HostLimits::new(1);
  // The one slot is held by an unread body...
  let held = do_fetch(&client, &limits, true, request("GET", &url)).await.expect("first fetch");
  // ...and a fetch without a slot goes past it.
  let free = tokio::time::timeout(Duration::from_secs(5), do_fetch(&client, &limits, false, request("GET", &url)))
    .await
    .expect("not capped");
  assert_eq!(free.expect("slotless fetch").status, 200);
  assert_eq!(hits.load(Ordering::SeqCst), 2);

  // A cooldown still holds it back.
  limits.cooldown(&format!("{addr}"), Duration::from_millis(300));
  let start = Instant::now();
  let cooled = do_fetch(&client, &limits, false, request("GET", &url)).await.expect("after the cooldown");
  assert_eq!(cooled.status, 200);
  assert!(start.elapsed() >= Duration::from_millis(250), "the cooldown was waited out");
  drop(held);
}

#[tokio::test]
async fn post_429_is_not_retried_and_cools_the_host() {
  let (addr, hits) = scripted_server(vec![TOO_MANY_SOON, OK, OK]).await;
  let client = test_client();
  let limits = HostLimits::new(2);

  let mut post = request("POST", &format!("http://{addr}/api"));
  post.body = Some(RequestBody::bytes(b"payload".to_vec()));
  let post = do_fetch(&client, &limits, true, post).await.expect("post");
  assert_eq!(post.status, 429);
  assert_eq!(hits.load(Ordering::SeqCst), 1);
  drop(post);

  // The cooldown holds back plain and cached fetches to that host alike.
  let start = Instant::now();
  let (_tmp, dir) = temp_dir("cooldown");
  let cache = Rc::new(Cache::new(dir, 1024 * 1024));
  let plain_url = format!("http://{addr}/api");
  let cached_url = format!("http://{addr}/img");
  let (plain, cached) = tokio::join!(
    do_fetch(&client, &limits, true, request("GET", &plain_url)),
    do_fetch_cached(&client, &limits, true, request("GET", &cached_url), cache, CacheMode::ForceCache),
  );
  assert_eq!(plain.expect("plain fetch").status, 200);
  assert_eq!(cached.expect("cached fetch").status, 200);
  // The Retry-After is whole seconds; allow for the time the POST took.
  assert!(start.elapsed() >= Duration::from_millis(900), "fetches started during the cooldown");
  assert_eq!(hits.load(Ordering::SeqCst), 3);
}

// --- TLS options and HTTP/2, against a local TLS server ---

use super::tls::{
  server_config_of, CA, CLIENT, CLIENT_KEY, CLIENT_PIN, SELF_SIGNED, SELF_SIGNED_KEY, SELF_SIGNED_PIN, SERVER,
  SERVER_KEY,
};
use crate::tls::{client_config, parse_pin, ClientAuth, ClientOptions, ServerConfig};

/// Serve `ok` over TLS on 127.0.0.1, one connection after another: HTTP/2
/// when the client agreed `h2` by ALPN, HTTP/1.1 otherwise.
async fn tls_server(config: Arc<ServerConfig>) -> String {
  use hyper_util::rt::{TokioExecutor, TokioIo};
  let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind test server");
  let addr = listener.local_addr().expect("test server addr");
  let acceptor = tokio_rustls::TlsAcceptor::from(config);
  tokio::spawn(async move {
    while let Ok((tcp, _)) = listener.accept().await {
      let acceptor = acceptor.clone();
      tokio::spawn(async move {
        let Ok(tls) = acceptor.accept(tcp).await else { return };
        let h2 = tls.get_ref().1.alpn_protocol() == Some(b"h2".as_slice());
        let io = TokioIo::new(tls);
        let service = hyper::service::service_fn(|_req| async {
          Ok::<_, std::convert::Infallible>(hyper::Response::new(http_body_util::Full::new(bytes::Bytes::from_static(
            b"ok",
          ))))
        });
        let _ = match h2 {
          true => hyper::server::conn::http2::Builder::new(TokioExecutor::new()).serve_connection(io, service).await,
          false => hyper::server::conn::http1::Builder::new().serve_connection(io, service).await,
        };
      });
    }
  });
  format!("https://{addr}/")
}

fn tls_client(opts: ClientOptions) -> Client {
  Client::with_tls("forge-test", &client_config(&opts).expect("client config")).expect("build client")
}

async fn get(client: &Client, limits: &HostLimits, url: &str) -> Result<ResponseData, String> {
  do_fetch(client, limits, true, request("GET", url)).await.map_err(|e| e.to_string())
}

fn ca_server() -> Arc<ServerConfig> {
  server_config_of(SERVER, SERVER_KEY, ClientAuth::None, &["h2", "http/1.1"]).config
}

#[tokio::test]
async fn a_client_with_ca_certs_trusts_a_private_ca() {
  let url = tls_server(ca_server()).await;
  let limits = HostLimits::new(2);
  let resp = get(&tls_client(ClientOptions { ca_certs: vec![CA.to_vec()], ..Default::default() }), &limits, &url)
    .await
    .expect("fetch");
  assert_eq!(resp.status, 200);
  let err = get(&test_client(), &limits, &url).await.err().expect("the default client rejects it");
  assert!(err.contains("invalid peer certificate"), "{err}");
}

#[tokio::test]
async fn mutual_tls_presents_the_client_certificate() {
  let url = tls_server(server_config_of(SERVER, SERVER_KEY, ClientAuth::Chain(vec![CA.to_vec()]), &[]).config).await;
  let limits = HostLimits::new(2);
  let with_cert = ClientOptions {
    ca_certs: vec![CA.to_vec()],
    cert: Some(CLIENT.to_vec()),
    key: Some(CLIENT_KEY.to_vec()),
    ..Default::default()
  };
  assert_eq!(get(&tls_client(with_cert), &limits, &url).await.expect("fetch").status, 200);
  let without = ClientOptions { ca_certs: vec![CA.to_vec()], ..Default::default() };
  assert!(get(&tls_client(without), &limits, &url).await.is_err(), "the server refuses a client without one");
}

#[tokio::test]
async fn a_pinned_client_trusts_the_key_and_rejects_another() {
  let url = tls_server(server_config_of(SELF_SIGNED, SELF_SIGNED_KEY, ClientAuth::None, &[]).config).await;
  let limits = HostLimits::new(2);
  let pinned = |pin: &str| tls_client(ClientOptions { pin: Some(parse_pin(pin).expect("pin")), ..Default::default() });
  assert_eq!(get(&pinned(SELF_SIGNED_PIN), &limits, &url).await.expect("fetch").status, 200);
  let err = get(&pinned(CLIENT_PIN), &limits, &url).await.err().expect("a pin mismatch fails");
  assert!(err.contains("does not match the pin"), "{err}");
}

#[tokio::test]
async fn an_http2_host_takes_no_slot() {
  let url = tls_server(ca_server()).await;
  let client = tls_client(ClientOptions { ca_certs: vec![CA.to_vec()], ..Default::default() });
  let limits = HostLimits::new(1);
  // The first response, its body unread, holds the one slot...
  let first = get(&client, &limits, &url).await.expect("first fetch");
  assert!(first.http2, "the server answered over HTTP/2");
  // ...and the host, now known to multiplex, takes the next request anyway.
  let second = tokio::time::timeout(Duration::from_secs(5), get(&client, &limits, &url)).await.expect("not capped");
  assert!(second.expect("second fetch").http2);
  drop(first);
}

#[tokio::test]
async fn a_blob_whose_file_changed_fails_the_send_as_not_readable_over_http2() {
  let url = tls_server(ca_server()).await;
  let client = tls_client(ClientOptions { ca_certs: vec![CA.to_vec()], ..Default::default() });
  let limits = HostLimits::new(1);
  let dir = TempDir::new("fetch-stale");
  let path = dir.join("source");
  std::fs::write(&path, b"before").expect("write the source");
  let path = path.to_string_lossy().into_owned();
  let (stale, _) = crate::blob::Blob::from_file(&path).await.expect("from_file");
  std::fs::write(&path, b"after, and longer").expect("change the source");
  let mut post = request("POST", &url);
  post.body = Some(RequestBody::blob(crate::blob::Blob::concat([crate::blob::Blob::from_bytes(&b"<"[..]), stale])));
  let error = do_fetch(&client, &limits, true, post).await.err().expect("the send fails");
  assert!(matches!(error, FetchError::NotReadable(_)), "{error}");
}

// --- redirects ---

/// The redirect steps of one hop, with no body unless a test gives one.
fn hop(method: &str, headers: &[(&str, &str)], status: u16, location: &str) -> Result<Hop, String> {
  let headers: Vec<(String, String)> = headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
  next_hop("http://a.test/x/y", method, &headers, false, false, status, location)
}

#[test]
fn a_redirect_resolves_the_location_against_the_current_url() {
  let next = hop("GET", &[], 302, "../z?q=1").expect("a hop");
  assert_eq!(next.url, "http://a.test/z?q=1");
  assert_eq!(next.method, "GET");
  assert!(hop("GET", &[], 302, "ftp://a.test/").is_err(), "not http(s)");
  assert!(hop("GET", &[], 302, "http://[::1").is_err(), "no URL");
}

#[test]
fn a_post_becomes_a_get_on_301_302_and_303() {
  let headers = [("content-type", "text/plain"), ("content-length", "3"), ("x-keep", "1")];
  for status in [301, 302, 303] {
    let next = next_hop("http://a.test/", "POST", &pairs(&headers), true, true, status, "/next").expect("a hop");
    assert_eq!(next.method, "GET", "{status}");
    assert!(!next.keep_body, "{status}");
    assert_eq!(next.headers, pairs(&[("x-keep", "1")]), "{status}");
  }
  // A 303 turns any method but GET and HEAD into a GET; 301 and 302 only a POST.
  assert_eq!(hop("PUT", &[], 303, "/n").expect("a hop").method, "GET");
  assert_eq!(hop("PUT", &[], 302, "/n").expect("a hop").method, "PUT");
  assert_eq!(hop("HEAD", &[], 303, "/n").expect("a hop").method, "HEAD");
}

#[test]
fn a_307_keeps_the_method_and_body_and_refuses_a_stream() {
  let next = next_hop("http://a.test/", "POST", &[], true, true, 307, "/n").expect("a hop");
  assert_eq!((next.method.as_str(), next.keep_body), ("POST", true));
  assert!(next_hop("http://a.test/", "POST", &[], true, false, 307, "/n").is_err());
  assert!(next_hop("http://a.test/", "PUT", &[], true, false, 302, "/n").is_err());
  // A 303 drops the body, so a stream does not matter.
  assert!(next_hop("http://a.test/", "POST", &[], true, false, 303, "/n").is_ok());
}

#[test]
fn credentials_do_not_cross_to_another_origin() {
  let headers = [("Authorization", "Bearer t"), ("cookie", "c=1"), ("x-keep", "1")];
  let same = next_hop("http://a.test/", "GET", &pairs(&headers), false, false, 302, "/n").expect("a hop");
  assert_eq!(same.headers, pairs(&headers));
  for other in ["http://b.test/", "https://a.test/", "http://a.test:8080/"] {
    let next = next_hop("http://a.test/", "GET", &pairs(&headers), false, false, 302, other).expect("a hop");
    assert_eq!(next.headers, pairs(&[("x-keep", "1")]), "{other}");
  }
}

fn pairs(headers: &[(&str, &str)]) -> Vec<(String, String)> {
  headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

/// Serve each connection by its request: `answer(path, request text)` is
/// the response's status line and headers (with no body). Counts requests.
async fn routed_server(answer: fn(&str, &str, &str) -> String) -> (String, Arc<AtomicUsize>) {
  let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind test server");
  let base = format!("http://{}", listener.local_addr().expect("test server addr"));
  let hits = Arc::new(AtomicUsize::new(0));
  let count = hits.clone();
  let origin = base.clone();
  tokio::spawn(async move {
    loop {
      let Ok((mut sock, _)) = listener.accept().await else { return };
      let mut buf = [0u8; 4096];
      let n = sock.read(&mut buf).await.unwrap_or(0);
      let request = String::from_utf8_lossy(&buf[..n]).to_string();
      let path = request.split_whitespace().nth(1).unwrap_or("/").to_string();
      count.fetch_add(1, Ordering::SeqCst);
      let head = answer(&origin, &path, &request);
      let _ = sock.write_all(format!("{head}content-length: 0\r\nconnection: close\r\n\r\n").as_bytes()).await;
    }
  });
  (base, hits)
}

/// `/hop/<n>` redirects to `/hop/<n - 1>` (a 302), `/hop/0` answers 200,
/// `/loop` redirects to itself, `/method` answers with the request line in
/// `x-request`.
fn chain(_origin: &str, path: &str, request: &str) -> String {
  if let Some(n) = path.strip_prefix("/hop/").and_then(|n| n.parse::<u32>().ok()) {
    return match n {
      0 => "HTTP/1.1 200 OK\r\n".to_string(),
      _ => format!("HTTP/1.1 302 Found\r\nlocation: /hop/{}\r\n", n - 1),
    };
  }
  match path {
    "/loop" => "HTTP/1.1 302 Found\r\nlocation: /loop\r\n".to_string(),
    "/nowhere" => "HTTP/1.1 302 Found\r\n".to_string(),
    "/see-other" => "HTTP/1.1 303 See Other\r\nlocation: /method\r\n".to_string(),
    "/method" => {
      let line = request.lines().next().unwrap_or("");
      let has_type = request.to_ascii_lowercase().contains("content-type");
      format!("HTTP/1.1 200 OK\r\nx-request: {line}\r\nx-content-type: {has_type}\r\n")
    }
    _ => "HTTP/1.1 404 Not Found\r\n".to_string(),
  }
}

#[tokio::test]
async fn a_redirect_chain_is_followed_and_reported() {
  let (base, hits) = routed_server(chain).await;
  let limits = HostLimits::new(2);
  let resp = do_fetch(&test_client(), &limits, true, request("GET", &format!("{base}/hop/3"))).await.expect("fetch");
  assert_eq!(resp.status, 200);
  assert!(resp.redirected);
  assert_eq!(resp.url, format!("{base}/hop/0"));
  assert_eq!(hits.load(Ordering::SeqCst), 4);

  let direct = do_fetch(&test_client(), &limits, true, request("GET", &format!("{base}/hop/0"))).await.expect("fetch");
  assert!(!direct.redirected);
}

#[tokio::test]
async fn a_303_after_a_post_arrives_as_a_get_without_its_body() {
  let (base, _) = routed_server(chain).await;
  let limits = HostLimits::new(2);
  let mut post = request("POST", &format!("{base}/see-other"));
  post.headers = pairs(&[("content-type", "text/plain")]);
  post.body = Some(RequestBody::bytes(b"payload".to_vec()));
  let resp = do_fetch(&test_client(), &limits, true, post).await.expect("fetch");
  let header = |name: &str| resp.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
  assert_eq!(header("x-request").as_deref(), Some("GET /method HTTP/1.1"));
  assert_eq!(header("x-content-type").as_deref(), Some("false"));
}

#[tokio::test]
async fn the_redirect_modes_error_and_manual() {
  let (base, hits) = routed_server(chain).await;
  let limits = HostLimits::new(2);
  let mut refuse = request("GET", &format!("{base}/hop/2"));
  refuse.redirect = RedirectMode::Error;
  let error = do_fetch(&test_client(), &limits, true, refuse).await.err().expect("a network error").to_string();
  assert!(error.contains("\"error\""), "{error}");

  let mut manual = request("GET", &format!("{base}/hop/2"));
  manual.redirect = RedirectMode::Manual;
  let resp = do_fetch(&test_client(), &limits, true, manual).await.expect("the 302 itself");
  assert_eq!(resp.status, 302);
  assert!(!resp.redirected);
  assert!(resp.headers.iter().any(|(k, v)| k == "location" && v == "/hop/1"));
  assert_eq!(hits.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn a_redirect_loop_ends_after_the_standards_count() {
  let (base, hits) = routed_server(chain).await;
  let limits = HostLimits::new(2);
  let error = do_fetch(&test_client(), &limits, true, request("GET", &format!("{base}/loop"))).await.err();
  assert!(error.expect("a network error").to_string().contains("redirects"));
  assert_eq!(hits.load(Ordering::SeqCst), REDIRECT_MAX as usize + 1);
}

#[test]
fn a_redirect_to_a_url_with_credentials_is_refused() {
  assert!(hop("GET", &[], 302, "http://user:pw@a.test/").is_err());
  assert!(hop("GET", &[], 302, "http://user@b.test/").is_err());
}

#[tokio::test]
async fn redirect_error_refuses_a_redirect_without_a_location() {
  let (base, _) = routed_server(chain).await;
  let limits = HostLimits::new(2);
  let mut refuse = request("GET", &format!("{base}/nowhere"));
  refuse.redirect = RedirectMode::Error;
  assert!(do_fetch(&test_client(), &limits, true, refuse).await.is_err());
  // Followed, a redirect without a `Location` is the response itself.
  let resp = do_fetch(&test_client(), &limits, true, request("GET", &format!("{base}/nowhere"))).await;
  assert_eq!(resp.expect("the 302").status, 302);
}

/// `data` coded as `format`, by forge's own codec.
fn encode(data: &[u8], format: crate::compression::Format) -> Vec<u8> {
  use crate::compression::{Codec, Direction, Step};
  let mut codec = Codec::new(format, Direction::Compress);
  let mut out = codec.step(Step::Push(data.to_vec())).expect("compress");
  out.extend(codec.step(Step::Finish).expect("finish"));
  while codec.pending() {
    out.extend(codec.step(Step::Next).expect("flush"));
  }
  out
}

/// Answer one connection with `head` and `body`, and hand back the request
/// it read.
async fn answer_once(head: String, body: Vec<u8>) -> (String, tokio::sync::oneshot::Receiver<String>) {
  let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind test server");
  let base = format!("http://{}", listener.local_addr().expect("test server addr"));
  let (tx, rx) = tokio::sync::oneshot::channel();
  tokio::spawn(async move {
    let Ok((mut sock, _)) = listener.accept().await else { return };
    let mut buf = [0u8; 4096];
    let n = sock.read(&mut buf).await.unwrap_or(0);
    let _ = tx.send(String::from_utf8_lossy(&buf[..n]).to_string());
    let mut out = format!("{head}content-length: {}\r\nconnection: close\r\n\r\n", body.len()).into_bytes();
    out.extend(body);
    let _ = sock.write_all(&out).await;
  });
  (base, rx)
}

async fn read_all(mut body: ByteStream) -> Result<Vec<u8>, String> {
  let mut out = Vec::new();
  while let Some(chunk) = std::future::poll_fn(|cx| body.as_mut().poll_next(cx)).await {
    out.extend_from_slice(&chunk.map_err(|e| e.to_string())?);
  }
  Ok(out)
}

/// `b"hello hello hello hello hello"` 100 times, coded `br` by the brotli
/// command-line tool (forge has no Brotli encoder).
const BR_HELLO_100: &str = "1f530be88d946ede445586966c206f45cf6175c042e28c170008";

#[tokio::test]
async fn a_gzip_deflate_or_br_body_is_decoded_and_offered() {
  use crate::compression::Format;
  let text = b"hello hello hello hello hello".repeat(100);
  let cases = [
    ("gzip", encode(&text, Format::Gzip)),
    ("deflate", encode(&text, Format::Deflate)),
    ("br", super::compression::unhex(BR_HELLO_100)),
  ];
  for (name, coded) in cases {
    let (base, request_text) = answer_once(format!("HTTP/1.1 200 OK\r\ncontent-encoding: {name}\r\n"), coded).await;
    let limits = HostLimits::new(2);
    let resp = do_fetch(&test_client(), &limits, true, request("GET", &base)).await.expect("fetch");
    assert_eq!(resp.body_length, None, "{name}: the coded length is not the body's");
    assert_eq!(read_all(resp.body).await.expect("decoded"), text, "{name}");
    let sent = request_text.await.expect("the request").to_ascii_lowercase();
    assert!(sent.contains("accept-encoding: gzip, deflate, br\r\n"), "{sent}");
  }
}

#[test]
fn a_coding_list_is_read_over_every_line() {
  use ContentCoding::{Br, Deflate, Gzip};
  let of = |lines: &[&str]| {
    decoding_of(&lines.iter().map(|v| ("Content-Encoding".to_string(), v.to_string())).collect::<Vec<_>>())
  };
  assert_eq!(of(&[]), Decoding::Raw);
  assert_eq!(of(&["GZip"]), Decoding::Codings(vec![Gzip]));
  assert_eq!(of(&["br, gzip"]), Decoding::Codings(vec![Br, Gzip]));
  assert_eq!(of(&["gzip, br"]), Decoding::Codings(vec![Gzip, Br]));
  assert_eq!(of(&["gzip", "br"]), Decoding::Codings(vec![Gzip, Br]), "two lines are one list");
  assert_eq!(of(&["br, identity", "", "deflate,"]), Decoding::Codings(vec![Br, Deflate]));
  assert_eq!(of(&["identity"]), Decoding::Raw);
  assert_eq!(of(&["gzip, zstd, br"]), Decoding::Raw, "an unknown coding anywhere passes the body on");
  assert_eq!(of(&["gzip", "x-unknown"]), Decoding::Raw);
  let many = ["gzip"; CONTENT_CODINGS_MAX + 1].join(", ");
  assert_eq!(of(&[&many]), Decoding::TooMany(CONTENT_CODINGS_MAX + 1));
  let most = ["gzip"; CONTENT_CODINGS_MAX].join(", ");
  assert_eq!(of(&[&most]), Decoding::Codings(vec![Gzip; CONTENT_CODINGS_MAX]));
}

/// The text of `BR_HELLO_100`, gzipped by `gzip -n -9`, then coded `br` by
/// the brotli command-line tool: a body coded `gzip, br`.
const BR_OVER_GZIP_HELLO_100: &str =
  "8f1a801f8b0800000000000203cb48cdc9c957c8c04e668c4a8e4a8e4a8e4a8e4a8e4a8e4a8e4a8e4a8e4a8e4a1292040017bbdb43540b000003";

#[tokio::test]
async fn a_list_of_codings_is_decoded_last_applied_first() {
  use crate::compression::Format;
  let text = b"hello hello hello hello hello".repeat(100);
  let gzip_over_br = encode(&super::compression::unhex(BR_HELLO_100), Format::Gzip);
  let br_over_gzip = super::compression::unhex(BR_OVER_GZIP_HELLO_100);
  let gzip_twice = encode(&encode(&text, Format::Gzip), Format::Gzip);
  let cases = [
    ("content-encoding: br, gzip\r\n", gzip_over_br.clone()),
    ("content-encoding: br\r\ncontent-encoding: gzip\r\n", gzip_over_br),
    ("content-encoding: gzip, br\r\n", br_over_gzip.clone()),
    ("content-encoding: gzip\r\ncontent-encoding: br\r\n", br_over_gzip),
    ("content-encoding: br, identity\r\n", super::compression::unhex(BR_HELLO_100)),
    ("content-encoding: gzip,gzip\r\n", gzip_twice),
  ];
  let limits = HostLimits::new(2);
  for (lines, coded) in cases {
    let (base, _) = answer_once(format!("HTTP/1.1 200 OK\r\n{lines}"), coded).await;
    let resp = do_fetch(&test_client(), &limits, true, request("GET", &base)).await.expect("fetch");
    assert_eq!(resp.body_length, None, "{lines}");
    assert_eq!(read_all(resp.body).await.expect("decoded"), text, "{lines}");
  }
}

#[tokio::test]
async fn a_list_with_an_unknown_coding_passes_on_and_one_too_long_fails() {
  let limits = HostLimits::new(2);
  let coded = super::compression::unhex(BR_HELLO_100);
  let (base, _) = answer_once("HTTP/1.1 200 OK\r\ncontent-encoding: br, zstd\r\n".to_string(), coded.clone()).await;
  let resp = do_fetch(&test_client(), &limits, true, request("GET", &base)).await.expect("fetch");
  assert_eq!(resp.body_length, Some(coded.len() as u64));
  assert_eq!(read_all(resp.body).await.expect("raw"), coded);

  let many = ["gzip"; CONTENT_CODINGS_MAX + 1].join(", ");
  let (base, _) = answer_once(format!("HTTP/1.1 200 OK\r\ncontent-encoding: {many}\r\n"), b"x".to_vec()).await;
  let resp = do_fetch(&test_client(), &limits, true, request("GET", &base)).await.expect("fetch");
  let error = read_all(resp.body).await.expect_err("too many codings");
  assert!(error.contains(&format!("more than {CONTENT_CODINGS_MAX}")), "{error}");
}

/// Wait until `cache` holds an entry for `key` whose meta contains `mark`.
async fn committed(cache: &Cache, key: &str, mark: &str) {
  // How long a background cache write may take to commit.
  const COMMIT_WAIT: Duration = Duration::from_secs(5);
  // How often the entry is looked for.
  const POLL: Duration = Duration::from_millis(10);
  let wait = async {
    loop {
      if let Some((meta, _)) = cache.lookup(key).await {
        if String::from_utf8_lossy(&meta).contains(mark) {
          return;
        }
      }
      tokio::time::sleep(POLL).await;
    }
  };
  tokio::time::timeout(COMMIT_WAIT, wait).await.expect("the entry is committed");
}

#[tokio::test]
async fn a_cache_entry_from_before_the_decoding_field_is_served_only_when_raw() {
  let (_tmp, dir) = temp_dir("legacy-entries");
  let cache = Rc::new(Cache::new(dir, 1024 * 1024));
  // Nothing listens here: an entry that is not served fails the fetch.
  let base = "http://127.0.0.1:1";
  let cases = [
    // Every body was stored as it came: a coded one is decoded now.
    ("gzip", r#"[["content-encoding","gzip"]]"#, false),
    ("x-gzip", r#"[["content-encoding","X-Gzip"]]"#, false),
    ("list", r#"[["content-encoding","gzip"],["content-encoding","br"]]"#, false),
    // One with no coding, or one this build does not decode, is stored as
    // it came now too.
    ("plain", r#"[["content-type","text/plain"]]"#, true),
    ("zstd", r#"[["content-encoding","zstd"]]"#, true),
  ];
  for (path, headers, served) in cases {
    let url = format!("{base}/{path}");
    let meta = format!(r#"{{"status":200,"status_text":"OK","url":"{url}","headers":{headers}}}"#);
    drain(cache.store(&url, meta.into_bytes(), crate::stream::from_bytes(b"stored".to_vec()))).await;
    committed(&cache, &url, "\"status\"").await;
    let limits = HostLimits::new(2);
    let resp =
      do_fetch_cached(&test_client(), &limits, true, request("GET", &url), cache.clone(), CacheMode::ForceCache).await;
    match served {
      true => assert_eq!(read_all(resp.expect("from the cache").body).await.expect("stored"), b"stored", "{path}"),
      false => assert!(resp.is_err(), "{path}: not served, so the network is asked"),
    }
  }
}

#[tokio::test]
async fn a_cache_entry_of_an_older_decoding_is_not_served() {
  let text = b"hello hello hello hello hello".repeat(100);
  let coded = super::compression::unhex(BR_HELLO_100);
  let (base, _) = answer_once("HTTP/1.1 200 OK\r\ncontent-encoding: br\r\n".to_string(), coded.clone()).await;
  let (_tmp, dir) = temp_dir("older-decoding");
  let cache = Rc::new(Cache::new(dir, 1024 * 1024));
  // An entry as a build that passed br bodies on stored it: the coded bytes,
  // and no decoding in its meta.
  let old_meta = format!(
    r#"{{"status":200,"status_text":"OK","url":"{base}","headers":[["content-encoding","br"]],"redirected":false}}"#
  );
  drain(cache.store(&base, old_meta.into_bytes(), crate::stream::from_bytes(coded))).await;
  committed(&cache, &base, "\"status\"").await;

  let limits = HostLimits::new(2);
  let client = test_client();
  let get = || do_fetch_cached(&client, &limits, true, request("GET", &base), cache.clone(), CacheMode::ForceCache);
  let fresh = get().await.expect("from the network");
  assert_eq!(read_all(fresh.body).await.expect("decoded"), text);
  // The network answer replaced the entry, and the next read is served from
  // it (the test server answers once).
  committed(&cache, &base, "\"decoding\":1").await;
  let cached = get().await.expect("from the cache");
  assert_eq!(read_all(cached.body).await.expect("stored decoded"), text);
}

/// A body of `head`, then `filler` for `count` chunks (forever when
/// `None`), always ready; it records when it is dropped.
struct Endless {
  head: Option<Vec<u8>>,
  filler: Vec<u8>,
  count: Option<usize>,
  polls: Arc<AtomicUsize>,
  dropped: Arc<AtomicBool>,
}

impl Endless {
  fn new(head: Vec<u8>, filler: &[u8], count: Option<usize>) -> (Endless, Arc<AtomicUsize>, Arc<AtomicBool>) {
    let (polls, dropped) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicBool::new(false)));
    let endless =
      Endless { head: Some(head), filler: filler.to_vec(), count, polls: polls.clone(), dropped: dropped.clone() };
    (endless, polls, dropped)
  }
}

impl futures_core::Stream for Endless {
  type Item = Result<bytes::Bytes, std::io::Error>;

  fn poll_next(
    self: std::pin::Pin<&mut Self>,
    _cx: &mut std::task::Context<'_>,
  ) -> std::task::Poll<Option<Self::Item>> {
    let this = self.get_mut();
    this.polls.fetch_add(1, Ordering::SeqCst);
    if let Some(head) = this.head.take() {
      return std::task::Poll::Ready(Some(Ok(head.into())));
    }
    match &mut this.count {
      Some(0) => return std::task::Poll::Ready(None),
      Some(count) => *count -= 1,
      None => {}
    }
    std::task::Poll::Ready(Some(Ok(this.filler.clone().into())))
  }
}

impl Drop for Endless {
  fn drop(&mut self) {
    self.dropped.store(true, Ordering::SeqCst);
  }
}

/// Raw deflate blocks that decode to nothing and never end the stream:
/// empty stored blocks (BFINAL 0, BTYPE 00, LEN 0, NLEN 0xffff), byte
/// aligned.
const EMPTY_STORED_BLOCK: [u8; 5] = [0x00, 0x00, 0x00, 0xff, 0xff];

#[tokio::test]
async fn a_decoder_that_ended_stops_reading_the_body() {
  use crate::compression::Format;
  let text = b"hello hello hello hello hello".repeat(100);
  let cases = [
    (ContentCoding::Br, super::compression::unhex(BR_HELLO_100)),
    (ContentCoding::Gzip, encode(&text, Format::Gzip)),
    (ContentCoding::Deflate, encode(&text, Format::Deflate)),
  ];
  for (coding, coded) in cases {
    // After the stream, junk without end.
    let (body, _, dropped) = Endless::new(coded, b"\0\0junk", None);
    let decoded = crate::fetch::decoded(Box::pin(body), Decoding::Codings(vec![coding]));
    let read = tokio::time::timeout(Duration::from_secs(5), read_all(decoded)).await;
    assert_eq!(read.expect("the read ends").expect("decoded"), text, "{coding:?}");
    assert!(dropped.load(Ordering::SeqCst), "{coding:?}: the rest of the body is not read");
  }
}

/// `"hello brotli"` coded br, then 64 MiB of zero bytes, all coded br again
/// by the brotli command-line tool: a body coded `br, br` whose outer
/// coding holds far more than the inner stream reads.
const BR_HELLO_THEN_ZEROS_OVER_BR: &str = "cfffff7ff88f9354edb1af010a001fe5401a5b1ab2c9698980382ab5f5b8a2a7deff1ff0ffff1ffe0980382c00d0bdffe7ffff3ffc1300715804a07bffcfffff7ff82700e2b00040f7fe3f1e00f04f00540107040002";

#[tokio::test]
async fn an_inner_coding_that_ends_stops_the_outer_one() {
  // Reads of the decoded body: the inner stream's one piece and its end,
  // where decoding the 64 MiB after it would take over a thousand steps.
  const READS_MAX: usize = 4;
  let coded = super::compression::unhex(BR_HELLO_THEN_ZEROS_OVER_BR);
  let mut body = crate::fetch::decoded(
    crate::stream::from_bytes(coded),
    Decoding::Codings(vec![ContentCoding::Br, ContentCoding::Br]),
  );
  let mut out = Vec::new();
  let mut reads = 0;
  while let Some(piece) = std::future::poll_fn(|cx| body.as_mut().poll_next(cx)).await {
    out.extend_from_slice(&piece.expect("decoded"));
    reads += 1;
    assert!(reads <= READS_MAX, "the outer coding is decoded on");
  }
  assert_eq!(out, b"hello brotli");
}

/// A waker that counts its wakes.
struct CountingWaker(AtomicUsize);

impl std::task::Wake for CountingWaker {
  fn wake(self: Arc<Self>) {
    self.0.fetch_add(1, Ordering::SeqCst);
  }
}

#[test]
fn one_read_takes_a_bounded_number_of_empty_steps() {
  use crate::fetch::DECODE_STEPS_PER_POLL;
  let (body, polls, _) = Endless::new(Vec::new(), &EMPTY_STORED_BLOCK, None);
  // Over two codings: the budget is the chain's, not each stage's.
  let mut decoded =
    crate::fetch::decoded(Box::pin(body), Decoding::Codings(vec![ContentCoding::Deflate, ContentCoding::Deflate]));
  let waker = Arc::new(CountingWaker(AtomicUsize::new(0)));
  let std_waker = std::task::Waker::from(waker.clone());
  let mut cx = std::task::Context::from_waker(&std_waker);
  assert!(decoded.as_mut().poll_next(&mut cx).is_pending());
  assert_eq!(waker.0.load(Ordering::SeqCst), 1, "the stream wakes itself to go on");
  assert!(polls.load(Ordering::SeqCst) <= DECODE_STEPS_PER_POLL + 1, "{}", polls.load(Ordering::SeqCst));
}

#[tokio::test]
async fn other_tasks_run_while_a_body_decodes_to_nothing() {
  // Chunks of empty blocks: a body that keeps the decoder busy and yields
  // nothing, long enough to take many reads.
  const CHUNKS: usize = 2000;
  const BLOCKS_PER_CHUNK: usize = 100;
  let filler = EMPTY_STORED_BLOCK.repeat(BLOCKS_PER_CHUNK);
  let (body, _, _) = Endless::new(Vec::new(), &filler, Some(CHUNKS));
  let decoded = crate::fetch::decoded(Box::pin(body), Decoding::Codings(vec![ContentCoding::Deflate]));
  let turns = Arc::new(AtomicUsize::new(0));
  let counted = turns.clone();
  // On this one-thread runtime, the counter only runs when the reader lets it.
  let counter = tokio::spawn(async move {
    loop {
      counted.fetch_add(1, Ordering::SeqCst);
      tokio::task::yield_now().await;
    }
  });
  let reader = tokio::spawn(async move {
    let error = read_all(decoded).await.expect_err("never ends its stream");
    (error, turns.load(Ordering::SeqCst))
  });
  let (error, turns_meanwhile) = reader.await.expect("the reader");
  counter.abort();
  assert!(error.contains("cut short"), "{error}");
  assert!(turns_meanwhile > 1, "the other task ran {turns_meanwhile} times");
}

/// The bound on coded bytes that decode to nothing in the tests: small, so
/// a body past it is cheap.
const TEST_CODED_MAX: u64 = 1024 * 1024;

/// `payload` in raw deflate stored blocks, as large as a stored block may
/// be (RFC 1951, 3.2.4): what a deflate stage decodes back to `payload`.
fn stored(payload: &[u8]) -> Vec<u8> {
  /// The most bytes of one stored block.
  const STORED_MAX: usize = 65535;
  let mut out = Vec::new();
  for block in payload.chunks(STORED_MAX) {
    let len = block.len() as u16;
    out.push(0);
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&(!len).to_le_bytes());
    out.extend_from_slice(block);
  }
  out
}

#[tokio::test]
async fn coded_input_that_decodes_to_nothing_fails_past_its_bound() {
  // Empty stored blocks per chunk of the deflate case, before wrapping.
  const BLOCKS: usize = 13000;
  // A Brotli header with an empty metadata block, then one empty metadata
  // block per byte, without end: padding that decodes to nothing.
  const BR_PADDING_START: u8 = 0x0c;
  const BR_PADDING: u8 = 0x06;
  let empty_blocks = EMPTY_STORED_BLOCK.repeat(BLOCKS);
  // Empty blocks inside three more deflate layers: each stage passes on
  // what the next one turns into nothing.
  let deflate_x4 = stored(&stored(&stored(&empty_blocks)));
  let br_padding = [BR_PADDING; 64 * 1024];
  let cases = [
    (vec![ContentCoding::Br], vec![BR_PADDING_START], br_padding.to_vec()),
    (vec![ContentCoding::Deflate], Vec::new(), empty_blocks.clone()),
    (vec![ContentCoding::Deflate; 4], Vec::new(), deflate_x4),
  ];
  for (codings, head, filler) in cases {
    let (body, _, dropped) = Endless::new(head, &filler, None);
    let decoded = crate::fetch::decoded_bounded(Box::pin(body), Decoding::Codings(codings.clone()), TEST_CODED_MAX);
    let read = tokio::time::timeout(Duration::from_secs(30), read_all(decoded)).await;
    let error = read.expect("the read ends").expect_err("nothing decoded");
    assert!(error.contains("coded bytes decoded to nothing"), "{codings:?}: {error}");
    assert!(dropped.load(Ordering::SeqCst), "{codings:?}: the body is not read on");
  }
}

/// A writer of the bits of a Brotli stream, least significant first (RFC
/// 7932, 2).
#[derive(Default)]
struct BrotliBits {
  bytes: Vec<u8>,
  bits: usize,
}

impl BrotliBits {
  /// The bits of a byte.
  const BYTE: usize = u8::BITS as usize;

  fn put(&mut self, count: usize, value: u32) {
    for at in 0..count {
      if self.bits.is_multiple_of(Self::BYTE) {
        self.bytes.push(0);
      }
      let last = self.bytes.len() - 1;
      self.bytes[last] |= (((value >> at) & 1) as u8) << (self.bits % Self::BYTE);
      self.bits += 1;
    }
  }

  /// Zero bits to the next byte, then `raw` as it is.
  fn raw(&mut self, raw: &[u8]) {
    self.bytes.extend_from_slice(raw);
    self.bits = self.bytes.len() * Self::BYTE;
  }
}

#[tokio::test]
async fn a_body_behind_the_largest_brotli_metadata_block_decodes() {
  // RFC 7932's largest metadata block: 2^24 bytes, its length minus one in
  // three bytes.
  const METADATA_BYTES: usize = 1 << 24;
  const LENGTH_BYTES: u32 = 3;
  let mut br = BrotliBits::default();
  br.put(1, 0); // WBITS: 16
  br.put(1, 0); // ISLAST
  br.put(2, 3); // MNIBBLES: 0, a metadata block
  br.put(1, 0); // reserved
  br.put(2, LENGTH_BYTES); // MSKIPBYTES
  br.put(24, (METADATA_BYTES - 1) as u32); // MSKIPLEN - 1
  br.raw(&vec![0; METADATA_BYTES]);
  br.put(1, 0); // ISLAST
  br.put(2, 0); // MNIBBLES: 4
  br.put(16, 5 - 1); // MLEN - 1
  br.put(1, 1); // ISUNCOMPRESSED
  br.raw(b"hello");
  br.put(1, 1); // ISLAST
  br.put(1, 1); // ISLASTEMPTY
  let decoded = crate::fetch::decoded(crate::stream::from_bytes(br.bytes), Decoding::Codings(vec![ContentCoding::Br]));
  assert_eq!(read_all(decoded).await.expect("decoded"), b"hello");
}

#[tokio::test]
async fn a_br_bomb_reaches_its_reader_in_bounded_pieces() {
  use crate::compression::OUTPUT_CHUNK_BYTES;
  // Pieces read: a few, far short of the 64 MiB the body decodes to.
  const PIECES: usize = 8;
  let coded = super::compression::unhex(super::compression::BR_ZEROS_64_MIB);
  let (base, _) = answer_once("HTTP/1.1 200 OK\r\ncontent-encoding: br\r\n".to_string(), coded).await;
  let limits = HostLimits::new(2);
  let mut body = do_fetch(&test_client(), &limits, true, request("GET", &base)).await.expect("fetch").body;
  for _ in 0..PIECES {
    let piece = std::future::poll_fn(|cx| body.as_mut().poll_next(cx)).await.expect("a piece").expect("decoded");
    assert!(piece.len() <= OUTPUT_CHUNK_BYTES, "{}", piece.len());
  }
}

#[tokio::test]
async fn corrupt_coded_data_is_a_body_error() {
  for coding in ["gzip", "br"] {
    let head = format!("HTTP/1.1 200 OK\r\ncontent-encoding: {coding}\r\n");
    let (base, _) = answer_once(head, b"not brotli, not gzip".to_vec()).await;
    let limits = HostLimits::new(2);
    let resp = do_fetch(&test_client(), &limits, true, request("GET", &base)).await.expect("fetch");
    let error = read_all(resp.body).await.expect_err("corrupt");
    assert!(error.contains("corrupt"), "{coding}: {error}");
  }
}

#[tokio::test]
async fn an_unknown_coding_is_passed_on() {
  let (base, _) = answer_once("HTTP/1.1 200 OK\r\ncontent-encoding: zstd\r\n".to_string(), b"raw".to_vec()).await;
  let limits = HostLimits::new(2);
  let resp = do_fetch(&test_client(), &limits, true, request("GET", &base)).await.expect("fetch");
  assert_eq!(read_all(resp.body).await.expect("raw"), b"raw");
}

#[tokio::test]
async fn a_request_that_names_its_coding_is_not_changed() {
  let (base, request_text) = answer_once("HTTP/1.1 200 OK\r\n".to_string(), b"x".to_vec()).await;
  let limits = HostLimits::new(2);
  let mut identity = request("GET", &base);
  identity.headers = pairs(&[("accept-encoding", "identity")]);
  let resp = do_fetch(&test_client(), &limits, true, identity).await.expect("fetch");
  drop(resp);
  let sent = request_text.await.expect("the request").to_ascii_lowercase();
  assert!(sent.contains("accept-encoding: identity") && !sent.contains("gzip"), "{sent}");
}

#[tokio::test]
async fn coded_bodies_decode_as_leniently_as_the_browsers() {
  use crate::compression::Format;
  let limits = HostLimits::new(2);
  // Two gzip members: both decode.
  let mut two = encode(b"first ", Format::Gzip);
  two.extend(encode(b"second", Format::Gzip));
  // Bytes after the last member: ignored.
  let mut trailing = encode(b"kept", Format::Gzip);
  trailing.extend_from_slice(b"\0\0garbage");
  // `deflate` sent as raw deflate, with no zlib header.
  let raw = encode(b"raw deflate", Format::DeflateRaw);
  let cases = [("gzip", two, &b"first second"[..]), ("gzip", trailing, b"kept"), ("deflate", raw, b"raw deflate")];
  for (coding, coded, plain) in cases {
    let (base, _) = answer_once(format!("HTTP/1.1 200 OK\r\ncontent-encoding: {coding}\r\n"), coded).await;
    let resp = do_fetch(&test_client(), &limits, true, request("GET", &base)).await.expect("fetch");
    assert_eq!(read_all(resp.body).await.expect("decoded"), plain, "{coding}");
  }
}

#[tokio::test]
async fn a_cut_short_coded_body_is_a_body_error() {
  use crate::compression::Format;
  let coded = encode(&b"long enough to be cut short".repeat(10), Format::Gzip);
  let half = coded[..coded.len() / 2].to_vec();
  let (base, _) = answer_once("HTTP/1.1 200 OK\r\ncontent-encoding: gzip\r\n".to_string(), half).await;
  let limits = HostLimits::new(2);
  let resp = do_fetch(&test_client(), &limits, true, request("GET", &base)).await.expect("fetch");
  let error = read_all(resp.body).await.expect_err("cut short");
  assert!(error.contains("cut short"), "{error}");
}

#[tokio::test]
async fn an_empty_coded_body_decodes_to_nothing() {
  let (base, _) = answer_once("HTTP/1.1 200 OK\r\ncontent-encoding: gzip\r\n".to_string(), Vec::new()).await;
  let limits = HostLimits::new(2);
  let resp = do_fetch(&test_client(), &limits, true, request("GET", &base)).await.expect("fetch");
  assert_eq!(read_all(resp.body).await.expect("empty"), b"");
}
