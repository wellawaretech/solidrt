// The dev-server proxy's reading of the dev server's answer: its network
// error becomes the fetch's, its report gives `redirected` and `url`, and
// its own headers do not reach the app.

use crate::go::proxy::relayed;
use forge::fetch::ResponseData;

fn answer(headers: &[(&str, &str)]) -> ResponseData {
  answer_with(200, headers)
}

fn answer_with(status: u16, headers: &[(&str, &str)]) -> ResponseData {
  ResponseData {
    status,
    status_text: "OK".to_string(),
    url: "http://dev/__proxy__".to_string(),
    headers: headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
    body: forge::stream::from_bytes(Vec::new()),
    body_length: Some(0),
    http2: false,
    redirected: false,
  }
}

#[test]
fn a_followed_redirect_is_reported() {
  let data = relayed(
    answer(&[
      ("x-solidrt-proxy-redirected", "1"),
      ("x-solidrt-proxy-final-url", "http://app.test/final"),
      ("content-type", "text/plain"),
    ]),
    "http://app.test/start".to_string(),
  )
  .expect("a response");
  assert!(data.redirected);
  assert_eq!(data.url, "http://app.test/final");
  assert_eq!(data.headers, vec![("content-type".to_string(), "text/plain".to_string())]);
}

#[test]
fn without_a_report_the_url_is_the_requested_one() {
  let data = relayed(answer(&[]), "http://app.test/start".to_string()).expect("a response");
  assert!(!data.redirected);
  assert_eq!(data.url, "http://app.test/start");
}

#[test]
fn the_dev_servers_network_error_is_the_fetchs() {
  let error =
    relayed(answer_with(502, &[("x-solidrt-proxy-error", "TypeError%3A%20redirect%20refused")]), String::new());
  assert_eq!(error.err().as_deref(), Some("TypeError: redirect refused"));
}

// A remote's response that carries the error header is no network error:
// the header counts on the proxy's own 502 only.
#[test]
fn an_error_header_on_another_status_is_not_an_error() {
  let data = relayed(answer(&[("x-solidrt-proxy-error", "spoofed")]), "http://app.test/".to_string());
  let data = data.expect("a response");
  assert_eq!(data.status, 200);
  assert!(data.headers.iter().all(|(k, _)| k != "x-solidrt-proxy-error"));
}
