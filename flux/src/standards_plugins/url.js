// The WHATWG URL Standard's URL and URLSearchParams. A per-engine source
// (plugins/js_source.rs), built once per context by url.rs, which installs
// the two classes as globals and keeps `internals` for Rust. Plain JS over
// the native parser (forge::url, over the url crate): a URL holds the record
// of its serialized href and the ten components the native getters computed,
// a setter asks the native side for the next record, and URLSearchParams
// holds a native list (forge::url::SearchParams: the list rules, the UTF-16
// sort, the query format) with an optional link to its URL, written through
// on every change (the standard's update steps). An iteration reads a
// snapshot of the pairs, taken in one native call when it starts and
// dropped on every change; after a change it reads the native list pair by
// pair, so an iterator sees a change made while it iterates.
//
// Left out, as packages/flux-types/standards/url.d.ts says:
// URL.createObjectURL and URL.revokeObjectURL (the File API's blob URL
// store), and URLPattern.
//
// deps: native, the natives over forge::url (url.rs): parse, canParse,
// set, and the list handles of newParams(query) and paramsOf(flatPairs);
// webidl, the exports of webidl.js. Every string that enters goes through
// its USVString conversion here, so the native side gets no lone
// surrogate.
export default ({ native, webidl }) => {
  let { INSPECT, isObject, brand, required, webIdl, pairIterable, sequence, toUSV } = webidl

  // The most characters of a URL or a base an "Invalid URL" message quotes:
  // the message names the input without carrying a whole data: URL.
  const ERROR_INPUT_MAX = 256
  // A token only this source holds: `new URL(FROM_RECORD, record)` adopts a
  // record the native parser already gave, with no second parse.
  const FROM_RECORD = {}

  function quoted(text) {
    return text.length > ERROR_INPUT_MAX ? `${text.slice(0, ERROR_INPUT_MAX)}...` : text
  }

  function invalid(input, base) {
    let message = `Invalid URL: ${quoted(input)}`
    if (base !== undefined) message += ` with base ${quoted(base)}`
    return new TypeError(message)
  }

  // What URL hands URLSearchParams and the reverse, and the brand tests of
  // both, set in their static blocks: the private fields stay private to
  // the two classes.
  let setQuery
  let bindParams
  let refillParams
  let paramsText
  let isURL
  let isParams
  let listOf

  class URL {
    #record
    #searchParams = null

    constructor(url, base = undefined) {
      if (url === FROM_RECORD) {
        this.#record = base
        return
      }
      required(arguments.length, 1, "URL")
      let input = toUSV(url)
      let baseText = base === undefined ? undefined : toUSV(base)
      let record = native.parse(input, baseText)
      if (record === null) throw invalid(input, baseText)
      this.#record = record
    }

    // The URL `url` names (relative to `base`), or null where the
    // constructor throws.
    static parse(url, base = undefined) {
      required(arguments.length, 1, "URL.parse")
      let record = native.parse(toUSV(url), base === undefined ? undefined : toUSV(base))
      return record === null ? null : new URL(FROM_RECORD, record)
    }

    static canParse(url, base = undefined) {
      required(arguments.length, 1, "URL.canParse")
      return native.canParse(toUSV(url), base === undefined ? undefined : toUSV(base))
    }

    static {
      isURL = (value) => #record in value
      setQuery = (url, query) => {
        let record = native.set(url.#record.href, "search", query)
        if (record !== null) url.#record = record
      }
    }

    // A setter the standard refuses leaves the URL as it was.
    #set(name, value) {
      let record = native.set(this.#record.href, name, toUSV(value))
      if (record !== null) this.#record = record
    }

    #refill() {
      if (this.#searchParams !== null) refillParams(this.#searchParams, this.#record.search)
    }

    get href() {
      brand(this, isURL, "URL.href")
      return this.#record.href
    }
    set href(value) {
      brand(this, isURL, "URL.href")
      let input = toUSV(value)
      let record = native.set(this.#record.href, "href", input)
      if (record === null) throw invalid(input, undefined)
      this.#record = record
      this.#refill()
    }
    get origin() {
      brand(this, isURL, "URL.origin")
      return this.#record.origin
    }
    get protocol() {
      brand(this, isURL, "URL.protocol")
      return this.#record.protocol
    }
    set protocol(value) {
      brand(this, isURL, "URL.protocol")
      this.#set("protocol", value)
    }
    get username() {
      brand(this, isURL, "URL.username")
      return this.#record.username
    }
    set username(value) {
      brand(this, isURL, "URL.username")
      this.#set("username", value)
    }
    get password() {
      brand(this, isURL, "URL.password")
      return this.#record.password
    }
    set password(value) {
      brand(this, isURL, "URL.password")
      this.#set("password", value)
    }
    get host() {
      brand(this, isURL, "URL.host")
      return this.#record.host
    }
    set host(value) {
      brand(this, isURL, "URL.host")
      this.#set("host", value)
    }
    get hostname() {
      brand(this, isURL, "URL.hostname")
      return this.#record.hostname
    }
    set hostname(value) {
      brand(this, isURL, "URL.hostname")
      this.#set("hostname", value)
    }
    get port() {
      brand(this, isURL, "URL.port")
      return this.#record.port
    }
    set port(value) {
      brand(this, isURL, "URL.port")
      this.#set("port", value)
    }
    get pathname() {
      brand(this, isURL, "URL.pathname")
      return this.#record.pathname
    }
    set pathname(value) {
      brand(this, isURL, "URL.pathname")
      this.#set("pathname", value)
    }
    get search() {
      brand(this, isURL, "URL.search")
      return this.#record.search
    }
    set search(value) {
      brand(this, isURL, "URL.search")
      this.#set("search", value)
      this.#refill()
    }
    get searchParams() {
      brand(this, isURL, "URL.searchParams")
      if (this.#searchParams === null) {
        this.#searchParams = new URLSearchParams(this.#record.search)
        bindParams(this.#searchParams, this)
      }
      return this.#searchParams
    }
    get hash() {
      brand(this, isURL, "URL.hash")
      return this.#record.hash
    }
    set hash(value) {
      brand(this, isURL, "URL.hash")
      this.#set("hash", value)
    }

    toString() {
      brand(this, isURL, "URL.toString")
      return this.#record.href
    }
    toJSON() {
      brand(this, isURL, "URL.toJSON")
      return this.#record.href
    }

    // The href and the ten components (the record holds exactly those).
    [INSPECT]() {
      brand(this, isURL, "URL")
      return { ...this.#record }
    }
  }
  webIdl(URL, "URL")

  class URLSearchParams {
    // The native list.
    #list
    // The view the pair iterators read: the native list (`handle`) and its
    // pairs as [name, value] arrays (`pairs`), null until read and again
    // after every change.
    #view
    // The URL this object is the searchParams of, or null.
    #url = null

    constructor(init = "") {
      if (isObject(init)) {
        // [name, value, name, value, ...], handed to the native list whole.
        let flat = []
        let iterate = init[Symbol.iterator]
        // Web IDL's GetMethod: null is no method, so the init is a record.
        if (iterate !== undefined && iterate !== null) {
          if (typeof iterate !== "function")
            throw new TypeError("URLSearchParams: the init's iterator is not a function")
          for (let pair of init) {
            let items = sequence(pair, "URLSearchParams", "pair")
            if (items.length !== 2) {
              throw new TypeError("URLSearchParams: each pair must hold exactly a name and a value")
            }
            flat.push(toUSV(items[0]), toUSV(items[1]))
          }
        } else {
          // A record<USVString, USVString>: the own enumerable keys. An
          // enumerable symbol key throws a TypeError in toUSV, as Web IDL's
          // conversion of the key does. Two keys that convert to one name
          // are one entry, the later value.
          let seen = new Map()
          for (let key of Reflect.ownKeys(init)) {
            let descriptor = Reflect.getOwnPropertyDescriptor(init, key)
            if (descriptor === undefined || !descriptor.enumerable) continue
            let name = toUSV(key)
            let value = toUSV(init[key])
            let at = seen.get(name)
            if (at === undefined) {
              seen.set(name, flat.length)
              flat.push(name, value)
            } else {
              flat[at + 1] = value
            }
          }
        }
        this.#list = native.paramsOf(flat)
        this.#view = { handle: this.#list, pairs: null }
      } else {
        this.#list = native.newParams(toUSV(init))
        this.#view = { handle: this.#list, pairs: null }
      }
    }

    static {
      isParams = (value) => #list in value
      bindParams = (params, url) => {
        params.#url = url
      }
      refillParams = (params, search) => {
        params.#list.replaceWithQuery(search)
        params.#view.pairs = null
      }
      paramsText = (value) => (isObject(value) && #list in value ? value.#list.serialize() : null)
    }

    // After every change: the snapshot goes, and the update steps run (the
    // URL's query becomes the serialized list; an empty list removes it).
    #update() {
      this.#view.pairs = null
      if (this.#url !== null) setQuery(this.#url, this.#list.serialize())
    }

    get size() {
      brand(this, isParams, "URLSearchParams.size")
      return this.#list.size
    }

    append(name, value) {
      brand(this, isParams, "URLSearchParams.append")
      required(arguments.length, 2, "URLSearchParams.append")
      this.#list.append(toUSV(name), toUSV(value))
      this.#update()
    }

    delete(name, value = undefined) {
      brand(this, isParams, "URLSearchParams.delete")
      required(arguments.length, 1, "URLSearchParams.delete")
      let key = toUSV(name)
      this.#list.delete(key, value === undefined ? undefined : toUSV(value))
      this.#update()
    }

    get(name) {
      brand(this, isParams, "URLSearchParams.get")
      required(arguments.length, 1, "URLSearchParams.get")
      return this.#list.get(toUSV(name))
    }

    getAll(name) {
      brand(this, isParams, "URLSearchParams.getAll")
      required(arguments.length, 1, "URLSearchParams.getAll")
      return this.#list.getAll(toUSV(name))
    }

    has(name, value = undefined) {
      brand(this, isParams, "URLSearchParams.has")
      required(arguments.length, 1, "URLSearchParams.has")
      let key = toUSV(name)
      return this.#list.has(key, value === undefined ? undefined : toUSV(value))
    }

    set(name, value) {
      brand(this, isParams, "URLSearchParams.set")
      required(arguments.length, 2, "URLSearchParams.set")
      let key = toUSV(name)
      this.#list.set(key, toUSV(value))
      this.#update()
    }

    // A stable sort by name in UTF-16 code units, JS's own string order.
    sort() {
      brand(this, isParams, "URLSearchParams.sort")
      this.#list.sort()
      this.#update()
    }

    toString() {
      brand(this, isParams, "URLSearchParams.toString")
      return this.#list.serialize()
    }

    [INSPECT]() {
      brand(this, isParams, "URLSearchParams")
      return this.#list.entries()
    }

    static {
      listOf = (value, api) => {
        brand(value, isParams, api)
        return value.#view
      }
    }
  }
  webIdl(URLSearchParams, "URLSearchParams")
  pairIterable(URLSearchParams, "URLSearchParams", listOf, {
    snapshot: (view) => (view.pairs = view.handle.flat()),
    size: (view) => view.handle.size,
    at: (view, index) => view.handle.at(index),
  })

  return { URL, URLSearchParams, internals: { paramsText } }
}
