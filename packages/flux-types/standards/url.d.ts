// URL and URLSearchParams, as the WHATWG URL Standard defines them, over the
// url crate's WHATWG parser. The whole surface of both interfaces, with the
// live link between a URL and its searchParams.
//
// Left out: URL.createObjectURL and URL.revokeObjectURL (the File API's blob
// URL store; flux has no loader for blob: URLs, so both are undefined and a
// `typeof` check works), and URLPattern (a standard of its own).
//
// The parser's known differences from the standard are the url crate's, and
// flux/tests/data/wpt-url/expected-failures.json lists each web-platform-tests
// case they affect:
// - Valid URLs that throw: `///test` (and `///host/path`) against a special
//   base such as `http://example.org/`, and a host with an `xn--` label that
//   the crate's IDNA step rejects (`https://xn--/`,
//   `http://a.b.c.xn--pokxncvks`).
//   The `host` and `hostname` setters refuse such a label too.
// - `file:` URLs: extra slashes are collapsed (`file:////foo` gives
//   `file:///foo`), a host is dropped before a Windows drive letter
//   (`C|` against `file://host/dir/file`), and `|` after a drive letter is
//   kept (`file:///w|/m`).
// - Non-special URLs: a backslash is read as a slash (`\a` and `\/a` against
//   `foo://foo/a`), `..` stops at a drive-letter segment (`..` against
//   `abc://x/y/z/C:/`), a path that starts with `/.//` keeps or loses its `/.`
//   in the wrong cases (the `pathname` and `hostname` setters), and an empty
//   `pathname` on `foo:///some/path` keeps one slash.
// - Spaces at the end of an opaque path (`data:space ?query`, `sc:x #y`) are
//   not percent-encoded where a query or fragment follows, and are removed
//   when the `search` or `hash` setter clears what followed them.
// - The `port` setter with a value of only tabs and newlines clears the
//   port; the standard leaves it.

/**
 * A parsed URL. Each component getter returns a string, `""` for an absent
 * part. A setter applies the standard's rules for that component; a value
 * the standard refuses leaves the URL as it was, without a throw. Only the
 * `href` setter throws.
 */
interface URL {
  /** The whole serialized URL. Setting it parses the value: a value that is no URL throws a `TypeError`. */
  href: string
  /** `"scheme://host:port"`, or `"null"` for an opaque origin (`data:`, `file:`). */
  readonly origin: string
  /** The scheme with its colon: `"https:"`. */
  protocol: string
  username: string
  password: string
  /** The host and, when it is not the scheme's default, the port: `"example.com:8080"`. */
  host: string
  /** The host without the port. An IPv6 address keeps its brackets. */
  hostname: string
  /** The port as text, `""` for the scheme's default port. */
  port: string
  pathname: string
  /** The query with its `?`, or `""`. */
  search: string
  /**
   * The query as name and value pairs. The same object on every read; a
   * change to it rewrites `search`, and a new `search` or `href` refills it.
   */
  readonly searchParams: URLSearchParams
  /** The fragment with its `#`, or `""`. */
  hash: string
  /** The `href`. */
  toString(): string
  /** The `href`, so `JSON.stringify` writes a URL as its string. */
  toJSON(): string
}

declare let URL: {
  prototype: URL
  /**
   * Parse `url`, relative to `base` when one is given. Throws a `TypeError`
   * ("Invalid URL: ...") when `url`, or `base`, is no URL.
   */
  new (url: string | URL, base?: string | URL): URL
  /** The URL `new URL(url, base)` makes, or `null` where it throws. */
  parse(url: string | URL, base?: string | URL): URL | null
  /** Whether `new URL(url, base)` succeeds. */
  canParse(url: string | URL, base?: string | URL): boolean
}

/**
 * A list of name and value pairs in the `application/x-www-form-urlencoded`
 * format, in order, a name possibly repeated.
 */
interface URLSearchParams {
  /** The number of pairs. */
  readonly size: number
  /** Add a pair at the end. */
  append(name: string, value: string): void
  /** Remove every pair of `name`, or with `value` only the pairs of `name` with that value. */
  delete(name: string, value?: string): void
  /** The value of the first pair of `name`, or `null`. */
  get(name: string): string | null
  /** The values of every pair of `name`, in order. */
  getAll(name: string): string[]
  /** Whether a pair of `name` (and of `value`, when given) exists. */
  has(name: string, value?: string): boolean
  /** Set the first pair of `name` to `value` and remove the others; append when there is none. */
  set(name: string, value: string): void
  /** Sort the pairs by name in UTF-16 code unit order; pairs of one name keep their order. */
  sort(): void
  /**
   * The serialized form: `name=value` joined with `&`, a space as `+`, every
   * other byte outside `*-._` and ASCII letters and digits percent-encoded.
   */
  toString(): string
  /** Call `callback(value, name, params)` for each pair, in order. */
  forEach(
    callback: (value: string, name: string, params: URLSearchParams) => void,
    thisArg?: any,
  ): void
  /** The `[name, value]` pairs. An iterator reads the live list: a change during the loop shows. */
  entries(): IterableIterator<[string, string]>
  keys(): IterableIterator<string>
  values(): IterableIterator<string>
  [Symbol.iterator](): IterableIterator<[string, string]>
}

declare let URLSearchParams: {
  prototype: URLSearchParams
  /**
   * Pairs from a query string (a leading `?` is skipped), from a sequence of
   * `[name, value]` pairs (another `URLSearchParams`, a `Map`, an array), or
   * from the own enumerable properties of a record. A pair that does not hold
   * exactly two items throws a `TypeError`.
   */
  new (
    init?:
      | string
      | string[][]
      | Iterable<readonly [string, string]>
      | Record<string, string>
      | URLSearchParams,
  ): URLSearchParams
}
