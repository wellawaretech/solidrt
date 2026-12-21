// Web IDL's JavaScript binding, the parts the per-engine sources share: how
// an interface is shaped (its members enumerable, its class string, its
// constants, a pair iterator), the brand check of `this`, the argument count
// check, and the conversions of an argument to a string, an integer, a
// dictionary or a sequence. A per-engine source (plugins/js_source.rs),
// built first, by webidl.rs; every other source takes its exports in its
// deps as `webidl`, so a rule of Web IDL is written once.
//
// What the helpers call (%IteratorPrototype%, the well-known symbols,
// `Object`, `Math`, `Number` and `Reflect` methods, `toWellFormed`) is
// captured here, when the source is built, before app code runs: an app
// that replaces a global or a prototype method changes none of it. What
// they read of an argument (its iterator, its `toString`) is the
// argument's, as Web IDL says.
export default () => {
  // The key under which a class says how the console prints it (Node's key,
  // which Deno and Bun honour too): a class whose state is hidden would
  // print as {}.
  const INSPECT = Symbol.for("nodejs.util.inspect.custom")
  // %IteratorPrototype%: what an interface's iterator prototype inherits
  // from (its Symbol.iterator returns the iterator itself).
  const ITERATOR_PROTOTYPE = Object.getPrototypeOf(Object.getPrototypeOf([][Symbol.iterator]()))
  // Web IDL's `unsigned short` and `long long` ranges. The long long ends
  // are the nearest doubles, 2^63 itself for the top.
  const UNSIGNED_SHORT_MAX = 65535
  const UNSIGNED_SHORT_RANGE = 65536
  const LONG_LONG_MIN = -(2 ** 63)
  const LONG_LONG_MAX = 2 ** 63
  const LONG_LONG_MODULO = 2 ** 64
  // The top of Web IDL's `unsigned long long` that a JS number holds
  // exactly.
  const UNSIGNED_LONG_LONG_MAX = Number.MAX_SAFE_INTEGER

  let defineProperty = Object.defineProperty
  let getOwnPropertyNames = Object.getOwnPropertyNames
  let getOwnPropertyDescriptor = Object.getOwnPropertyDescriptor
  let ownKeys = Reflect.ownKeys
  let reject = Promise.reject.bind(Promise)
  let setPrototypeOf = Object.setPrototypeOf
  let { trunc, floor, min, max, round } = Math
  let { isFinite: numberIsFinite, isNaN: numberIsNaN } = Number
  let apply = Reflect.apply
  let toWellFormed = String.prototype.toWellFormed
  const ITERATOR = Symbol.iterator
  const TO_STRING_TAG = Symbol.toStringTag

  function isObject(value) {
    return (typeof value === "object" && value !== null) || typeof value === "function"
  }

  // The brand check of an operation or attribute: `value` (its `this`, or an
  // argument) is an object `has` says carries the interface's state, else a
  // TypeError. `has` is the class's own test, `#field in value` for private
  // fields or a WeakMap's `has`.
  function brand(value, has, api) {
    if (!isObject(value) || !has(value)) throw new TypeError(`${api}: Illegal invocation`)
  }

  // The state `map` holds for `value`, by the same check: for a class that
  // keeps its state in a WeakMap.
  function slot(map, value, api) {
    let state = map.get(value)
    if (state === undefined) throw new TypeError(`${api}: Illegal invocation`)
    return state
  }

  // A promise-returning operation rejects where it would throw (a failed
  // brand check, a bad argument), as Web IDL says: `run` is its body.
  function promised(run) {
    try {
      return run()
    } catch (error) {
      return reject(error)
    }
  }

  // A native class's members as Web IDL has them, where rquickjs leaves a
  // function's name empty and a method not enumerable: each method of
  // `target` (a prototype or a class) named for its key (`get`,
  // `[Symbol.iterator]`), each accessor's functions `get <key>` and
  // `set <key>`, and the methods with a string key enumerable. Once, when
  // the class is set up; a failed brand check names the member by it.
  function nameMembers(target) {
    for (let key of ownKeys(target)) {
      if (key === "constructor" || key === "prototype" || key === "length" || key === "name")
        continue
      let name = typeof key === "symbol" ? `[${key.description}]` : key
      let descriptor = getOwnPropertyDescriptor(target, key)
      if (typeof descriptor.value === "function") {
        defineProperty(descriptor.value, "name", { value: name })
        if (typeof key === "string") defineProperty(target, key, { enumerable: true })
      }
      if (typeof descriptor.get === "function")
        defineProperty(descriptor.get, "name", { value: `get ${name}` })
      if (typeof descriptor.set === "function")
        defineProperty(descriptor.set, "name", { value: `set ${name}` })
    }
  }

  // The check of an operation's required arguments: `count` is the call's
  // argument count.
  function required(count, needed, api) {
    if (count < needed) {
      let noun = needed === 1 ? "argument" : "arguments"
      throw new TypeError(`${api}: ${needed} ${noun} required, but only ${count} present`)
    }
  }

  // An interface's shape: its operations and attributes enumerable, on the
  // prototype and on the class, and `tag` as the prototype's
  // Symbol.toStringTag (`Object.prototype.toString` gives "[object URL]").
  // Symbol-keyed members (the inspect method) stay as they are.
  function webIdl(cls, tag) {
    for (let target of [cls.prototype, cls]) {
      for (let name of getOwnPropertyNames(target)) {
        // The members the class syntax defines stay as it defines them.
        if (name === "constructor" || name === "prototype" || name === "length" || name === "name")
          continue
        defineProperty(target, name, { enumerable: true })
      }
    }
    defineProperty(cls.prototype, TO_STRING_TAG, { value: tag, configurable: true })
  }

  // An interface's constants, on the class and on its prototype: read-only,
  // not configurable.
  function constants(cls, table) {
    for (let name of getOwnPropertyNames(table)) {
      let descriptor = {
        value: table[name],
        enumerable: true,
        writable: false,
        configurable: false,
      }
      defineProperty(cls, name, descriptor)
      defineProperty(cls.prototype, name, descriptor)
    }
  }

  // A pair iterable (`iterable<K, V>`): `entries`, `keys`, `values` and
  // `forEach` on `cls`'s prototype, enumerable, and Symbol.iterator as
  // `entries`; the iterators have a prototype of their own, tagged
  // "<tag> Iterator". `listOf(object, api)` is the live list of
  // [key, value] pairs of an instance (after its brand check), an array.
  // With `native`, it is a view of a native list instead, `{ pairs }`: a
  // flat snapshot (key, value, key, value, ...), or null after a change.
  // An iteration that starts takes a snapshot (`native.snapshot(view)` sets
  // `pairs`); a step reads the snapshot, or, once a change dropped it, one
  // pair of the native list (`native.size(view)`, the [key, value] of
  // `native.at(view, index)`). An iterator reads by index on every `next`,
  // so a change while iterating shows.
  function pairIterable(cls, tag, listOf, native = undefined) {
    let isIterator
    // The name a failed brand check of `next` gives, made once.
    let nextApi = `${tag} Iterator.next`
    class PairIterator {
      #list
      #kind
      #index = 0

      constructor(list, kind) {
        this.#list = list
        this.#kind = kind
      }

      next() {
        brand(this, isIterator, nextApi)
        if (this.#index >= this.#list.length) return { value: undefined, done: true }
        // By index, not destructured: an app's array iterator plays no part.
        let pair = this.#list[this.#index++]
        let key = pair[0]
        let value = pair[1]
        if (this.#kind === "keys") return { value: key, done: false }
        if (this.#kind === "values") return { value, done: false }
        return { value: [key, value], done: false }
      }

      static {
        isIterator = (value) => #list in value
        // Over a view: the same steps on its snapshot, or on the native
        // list once a change dropped the snapshot. A method, as `next`
        // above is (no prototype, not a constructor).
        if (native !== undefined) {
          let { next } = {
            next() {
              brand(this, isIterator, nextApi)
              let view = this.#list
              let list = view.pairs
              let key
              let value
              if (list !== null) {
                let at = 2 * this.#index
                if (at >= list.length) return { value: undefined, done: true }
                this.#index++
                key = list[at]
                value = list[at + 1]
              } else {
                if (this.#index >= native.size(view)) return { value: undefined, done: true }
                let pair = native.at(view, this.#index++)
                key = pair[0]
                value = pair[1]
              }
              if (this.#kind === "keys") return { value: key, done: false }
              if (this.#kind === "values") return { value, done: false }
              return { value: [key, value], done: false }
            },
          }
          PairIterator.prototype.next = next
        }
      }
    }
    setPrototypeOf(PairIterator.prototype, ITERATOR_PROTOTYPE)
    delete PairIterator.prototype.constructor
    webIdl(PairIterator, `${tag} Iterator`)

    // The list an iteration starts on: a view takes its snapshot.
    function started(list) {
      if (native !== undefined && list.pairs === null) native.snapshot(list)
      return list
    }

    let members = {
      entries() {
        return new PairIterator(started(listOf(this, `${tag}.entries`)), "entries")
      },
      keys() {
        return new PairIterator(started(listOf(this, `${tag}.keys`)), "keys")
      },
      values() {
        return new PairIterator(started(listOf(this, `${tag}.values`)), "values")
      },
      forEach(callback, thisArg = undefined) {
        let source = listOf(this, `${tag}.forEach`)
        required(arguments.length, 1, `${tag}.forEach`)
        if (typeof callback !== "function")
          throw new TypeError(`${tag}.forEach: the callback is not a function`)
        started(source)
        for (let i = 0; ; i++) {
          let key
          let value
          if (native === undefined) {
            if (i >= source.length) break
            key = source[i][0]
            value = source[i][1]
          } else if (source.pairs !== null) {
            if (2 * i >= source.pairs.length) break
            key = source.pairs[2 * i]
            value = source.pairs[2 * i + 1]
          } else {
            if (i >= native.size(source)) break
            let pair = native.at(source, i)
            key = pair[0]
            value = pair[1]
          }
          apply(callback, thisArg, [value, key, this])
        }
      },
    }
    for (let name of getOwnPropertyNames(members)) {
      defineProperty(cls.prototype, name, {
        value: members[name],
        writable: true,
        enumerable: true,
        configurable: true,
      })
    }
    defineProperty(cls.prototype, ITERATOR, {
      value: members.entries,
      writable: true,
      configurable: true,
    })
  }

  // A dictionary argument: undefined and null are an empty one, another
  // primitive is a TypeError naming the argument (`what`).
  function dictionary(value, api, what = "options") {
    if (value === undefined || value === null) return {}
    if (!isObject(value)) throw new TypeError(`${api}: the ${what} must be an object`)
    return value
  }

  // Whether `value` is an object with a Symbol.iterator method: what a union
  // with a sequence tells a sequence by.
  function isIterable(value) {
    return isObject(value) && typeof value[ITERATOR] === "function"
  }

  // A sequence argument as an array, each item through `convert`; anything
  // but an iterable object is a TypeError naming the argument (`what`).
  function sequence(value, api, what, convert = (item) => item) {
    if (!isIterable(value)) throw new TypeError(`${api}: the ${what} must be a sequence`)
    let items = []
    for (let item of value) items[items.length] = convert(item)
    return items
  }

  // DOMString: the string form of `value` (a symbol is a TypeError).
  function toDOMString(value) {
    return `${value}`
  }

  // USVString: the string form, a lone surrogate replaced by U+FFFD.
  function toUSV(value) {
    return apply(toWellFormed, `${value}`, [])
  }

  // The integer conversions read the value with ToNumber (`+value`), which
  // throws for a BigInt and a symbol, as Web IDL says.

  // An integer conversion's start: NaN and the infinities as 0, truncated
  // toward zero, -0 as 0.
  function truncated(value) {
    let n = +value
    return numberIsFinite(n) ? trunc(n) + 0 : 0
  }

  // `unsigned long`: wraps modulo 2^32.
  function toUnsignedLong(value) {
    return +value >>> 0
  }

  // `unsigned short`: wraps modulo 2^16.
  function toUnsignedShort(value) {
    return toUnsignedLong(value) % UNSIGNED_SHORT_RANGE
  }

  // `long long`: a value in range is kept exactly; one outside it wraps
  // modulo 2^64 into the signed range.
  function toLongLong(value) {
    let n = truncated(value)
    if (n >= LONG_LONG_MIN && n < LONG_LONG_MAX) return n
    n -= floor(n / LONG_LONG_MODULO) * LONG_LONG_MODULO
    return n >= LONG_LONG_MAX ? n - LONG_LONG_MODULO : n
  }

  // [Clamp]: NaN as 0, clamped to low..high, rounded half to even.
  function clamped(value, low, high) {
    let n = +value
    if (numberIsNaN(n)) return 0
    n = min(max(n, low), high)
    let rounded = round(n)
    if (rounded - n === 0.5 && rounded % 2 !== 0) rounded -= 1
    return rounded + 0
  }

  // [Clamp] unsigned short.
  function toClampedUnsignedShort(value) {
    return clamped(value, 0, UNSIGNED_SHORT_MAX)
  }

  // [Clamp] long long.
  function toClampedLongLong(value) {
    return clamped(value, LONG_LONG_MIN, LONG_LONG_MAX)
  }

  // [EnforceRange] unsigned long long: NaN and the infinities, and a value
  // outside 0..2^53 - 1 after truncation, are a TypeError.
  function toEnforcedUnsignedLongLong(value, api) {
    let n = +value
    if (!numberIsFinite(n)) throw new TypeError(`${api}: the value is not a finite number`)
    n = trunc(n) + 0
    if (n < 0 || n > UNSIGNED_LONG_LONG_MAX)
      throw new TypeError(`${api}: the value is out of range`)
    return n
  }

  return {
    INSPECT,
    ITERATOR_PROTOTYPE,
    isObject,
    brand,
    slot,
    promised,
    nameMembers,
    required,
    webIdl,
    constants,
    pairIterable,
    dictionary,
    isIterable,
    sequence,
    toDOMString,
    toUSV,
    toUnsignedLong,
    toUnsignedShort,
    toLongLong,
    toClampedUnsignedShort,
    toClampedLongLong,
    toEnforcedUnsignedLongLong,
  }
}
