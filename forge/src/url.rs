//! The WHATWG URL parser and the `application/x-www-form-urlencoded` query
//! format, over the `url` crate: what the `URL` and `URLSearchParams`
//! globals of flux marshal, and what the Fetch types parse a URL and a form
//! body with, and the list a `URLSearchParams` holds (`SearchParams`).
//! Plain values in and out; no object lives per URL.
//!
//! A URL crosses as a [`UrlRecord`]: its serialized `href` and the ten
//! strings the standard's getters return, computed by `url::quirks`, the
//! crate's own WHATWG getter and setter set. A setter is a reparse of the
//! `href` ([`set`]). The parser's known differences from the standard are the
//! `url` crate's; flux/tests/data/wpt-url/expected-failures.json records
//! them against the web-platform-tests data.

use ::url::{form_urlencoded, quirks, Url};

use crate::value::Value;

/// A parsed URL as the standard's getters see it: `href`, the serialized
/// URL, and the components derived from it (`protocol` keeps its `:`,
/// `search` its `?`, `hash` its `#`; an absent part is the empty string;
/// `origin` is `"null"` for an opaque origin).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UrlRecord {
  pub href: String,
  pub origin: String,
  pub protocol: String,
  pub username: String,
  pub password: String,
  pub host: String,
  pub hostname: String,
  pub port: String,
  pub pathname: String,
  pub search: String,
  pub hash: String,
}

impl UrlRecord {
  /// Whether the URL carries a username or a password, which a request URL
  /// may not (the Fetch standard's `Request` constructor and redirects).
  pub fn has_credentials(&self) -> bool {
    !self.username.is_empty() || !self.password.is_empty()
  }

  fn of(url: &Url) -> UrlRecord {
    UrlRecord {
      href: quirks::href(url).to_string(),
      origin: quirks::origin(url),
      protocol: quirks::protocol(url).to_string(),
      username: quirks::username(url).to_string(),
      password: quirks::password(url).to_string(),
      host: quirks::host(url).to_string(),
      hostname: quirks::hostname(url).to_string(),
      port: quirks::port(url).to_string(),
      pathname: quirks::pathname(url).to_string(),
      search: quirks::search(url).to_string(),
      hash: quirks::hash(url).to_string(),
    }
  }
}

/// An object keyed by the field names.
impl From<UrlRecord> for Value {
  fn from(r: UrlRecord) -> Value {
    Value::map([
      ("href", r.href),
      ("origin", r.origin),
      ("protocol", r.protocol),
      ("username", r.username),
      ("password", r.password),
      ("host", r.host),
      ("hostname", r.hostname),
      ("port", r.port),
      ("pathname", r.pathname),
      ("search", r.search),
      ("hash", r.hash),
    ])
  }
}

/// A component the standard has a setter for. `origin` has none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Component {
  Href,
  Protocol,
  Username,
  Password,
  Host,
  Hostname,
  Port,
  Pathname,
  Search,
  Hash,
}

impl Component {
  /// The component of a getter's name (`"hostname"`), `None` for any other
  /// name.
  pub fn from_name(name: &str) -> Option<Component> {
    Some(match name {
      "href" => Component::Href,
      "protocol" => Component::Protocol,
      "username" => Component::Username,
      "password" => Component::Password,
      "host" => Component::Host,
      "hostname" => Component::Hostname,
      "port" => Component::Port,
      "pathname" => Component::Pathname,
      "search" => Component::Search,
      "hash" => Component::Hash,
      _ => return None,
    })
  }
}

/// `input` parsed on its own, or against `base` when one is given; `None`
/// when either does not parse (the standard's one failure).
fn parse_url(input: &str, base: Option<&str>) -> Option<Url> {
  match base {
    None => Url::parse(input).ok(),
    Some(base) => {
      let base = Url::parse(base).ok()?;
      Url::options().base_url(Some(&base)).parse(input).ok()
    }
  }
}

/// The URL parser: `input` on its own, or relative to `base`. `None` when
/// `input` or `base` is no URL.
pub fn parse(input: &str, base: Option<&str>) -> Option<UrlRecord> {
  parse_url(input, base).map(|url| UrlRecord::of(&url))
}

/// Whether [`parse`] gives a URL, without building its record.
pub fn can_parse(input: &str, base: Option<&str>) -> bool {
  parse_url(input, base).is_some()
}

/// The URL `href` after the setter of `component` ran with `value`. A
/// setter the standard refuses (a port on a `file:` URL, a host on an
/// opaque path) leaves the URL as it was and returns its record unchanged.
/// `None` only when `component` is `Href` and `value` does not parse (the
/// one setter that throws), or when `href` itself is no URL.
pub fn set(href: &str, component: Component, value: &str) -> Option<UrlRecord> {
  if component == Component::Href {
    return parse(value, None);
  }
  let mut url = Url::parse(href).ok()?;
  // A refused setter returns `Err(())` and has changed nothing; the
  // standard ignores it, so the result is not looked at.
  let _ = match component {
    // Answered above: the `href` setter is a parse of its own.
    Component::Href => Ok(()),
    Component::Protocol => quirks::set_protocol(&mut url, value),
    Component::Username => quirks::set_username(&mut url, value),
    Component::Password => quirks::set_password(&mut url, value),
    Component::Host => quirks::set_host(&mut url, value),
    Component::Hostname => quirks::set_hostname(&mut url, value),
    Component::Port => quirks::set_port(&mut url, value),
    Component::Pathname => {
      quirks::set_pathname(&mut url, value);
      Ok(())
    }
    Component::Search => {
      quirks::set_search(&mut url, value);
      Ok(())
    }
    Component::Hash => {
      quirks::set_hash(&mut url, value);
      Ok(())
    }
  };
  Some(UrlRecord::of(&url))
}

/// The `application/x-www-form-urlencoded` parser: `input`'s name and value
/// pairs, in order. `+` is a space, a percent sequence is a byte, the bytes
/// decode as UTF-8 with U+FFFD for what is not; a bad percent sequence stays
/// as it is. It takes bytes, as the standard's parser does: a body read for
/// `formData()` is not text yet.
pub fn parse_query(input: &[u8]) -> Vec<(String, String)> {
  form_urlencoded::parse(input).into_owned().collect()
}

/// `parse_query` bounded to `max` pairs: `None` when `input` holds more.
/// The parse stops at the first pair past the bound, so a body of millions
/// of tiny pairs never becomes a list of them (`formData()`'s `maxParts`).
pub fn parse_query_at_most(input: &[u8], max: usize) -> Option<Vec<(String, String)>> {
  let pairs: Vec<(String, String)> = form_urlencoded::parse(input).into_owned().take(max.saturating_add(1)).collect();
  (pairs.len() <= max).then_some(pairs)
}

/// The `application/x-www-form-urlencoded` serializer: `name=value` pairs
/// joined with `&`, a space as `+`, every byte outside the unreserved set
/// (`*-._`, ASCII letters and digits) percent-encoded as UTF-8.
pub fn serialize_query(pairs: &[(String, String)]) -> String {
  form_urlencoded::Serializer::new(String::new()).extend_pairs(pairs).finish()
}

/// The URL standard's `URLSearchParams` list: (name, value) pairs in order,
/// with the standard's list operations. Names and values are Unicode
/// strings (a host converts each to a USVString first), so `sort` orders
/// by UTF-16 code units, the standard's order, which differs from the
/// UTF-8 byte order above U+FFFF.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchParams {
  pairs: Vec<(String, String)>,
}

impl SearchParams {
  /// The list of a query string (one `?` at its start ignored), parsed as
  /// `parse_query` does.
  pub fn from_query(query: &str) -> SearchParams {
    SearchParams { pairs: parse_query(query.strip_prefix('?').unwrap_or(query).as_bytes()) }
  }

  /// The list over `pairs`, as they are.
  pub fn from_pairs(pairs: Vec<(String, String)>) -> SearchParams {
    SearchParams { pairs }
  }

  /// Make the list that of `query` (the URL's query changed).
  pub fn replace_with_query(&mut self, query: &str) {
    *self = SearchParams::from_query(query);
  }

  /// The number of pairs.
  pub fn len(&self) -> usize {
    self.pairs.len()
  }

  pub fn is_empty(&self) -> bool {
    self.pairs.is_empty()
  }

  pub fn pairs(&self) -> &[(String, String)] {
    &self.pairs
  }

  /// The pair at `index`, or none past the end.
  pub fn entry(&self, index: usize) -> Option<&(String, String)> {
    self.pairs.get(index)
  }

  pub fn append(&mut self, name: String, value: String) {
    self.pairs.push((name, value));
  }

  /// Remove the pairs of `name`, only those whose value is `value` when
  /// one is given.
  pub fn delete(&mut self, name: &str, value: Option<&str>) {
    self.pairs.retain(|(n, v)| n != name || value.is_some_and(|value| v != value));
  }

  /// The value of the first pair of `name`.
  pub fn get(&self, name: &str) -> Option<&str> {
    self.pairs.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
  }

  /// The values of every pair of `name`, in order.
  pub fn get_all(&self, name: &str) -> Vec<String> {
    self.pairs.iter().filter(|(n, _)| n == name).map(|(_, v)| v.clone()).collect()
  }

  /// Whether a pair of `name` is there, with `value` when one is given.
  pub fn has(&self, name: &str, value: Option<&str>) -> bool {
    self.pairs.iter().any(|(n, v)| n == name && value.is_none_or(|value| v == value))
  }

  /// The first pair of `name` takes `value` and the others of the name go,
  /// or the pair is appended.
  pub fn set(&mut self, name: String, value: String) {
    match self.pairs.iter().position(|(n, _)| *n == name) {
      Some(first) => {
        self.pairs[first].1 = value;
        let mut i = 0;
        self.pairs.retain(|(n, _)| {
          i += 1;
          i - 1 <= first || *n != name
        });
      }
      None => self.pairs.push((name, value)),
    }
  }

  /// A stable sort by name in UTF-16 code units.
  pub fn sort(&mut self) {
    self.pairs.sort_by(|(a, _), (b, _)| a.encode_utf16().cmp(b.encode_utf16()));
  }

  /// The list as a query string (`serialize_query`).
  pub fn serialize(&self) -> String {
    serialize_query(&self.pairs)
  }
}
