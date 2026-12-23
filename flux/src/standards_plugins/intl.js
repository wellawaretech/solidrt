// ECMA-402's Intl, en-US: the abstract operations a constructor needs
// (CanonicalizeLocaleList, the option readers, the locale resolution),
// Intl.getCanonicalLocales and the Intl object. A per-engine source
// (plugins/js_source.rs) built once per context by intl.rs, which installs
// the Intl global; intl_datetime.js adds Intl.DateTimeFormat to the Intl
// object exported here.
//
// JS reads every option bag in the order ECMA-402 gives (an app sees the
// order through getters), converts the values, checks the brands through
// private fields and shapes the results; the rules that need no engine
// (the tag syntax and canonical form, the locale lookup, the formatting)
// are forge::intl's, reached through the natives.
//
// Left out, as packages/flux-types/README.md says: every locale but en-US
// and en (another resolves to en-US), Intl.supportedValuesOf and every
// constructor but DateTimeFormat (Collator, NumberFormat, PluralRules,
// ListFormat, Locale, Segmenter, RelativeTimeFormat, DisplayNames,
// DurationFormat), and DateTimeFormat's formatRange and formatRangeToParts.
// A left-out constructor or method is absent; a left-out option value
// throws a RangeError that names it. The toLocaleString family keeps the
// engine's own methods.
//
// Every global and prototype method the two sources call comes from
// intrinsics.js (`deps.intrinsics`), captured before app code runs: an app
// that replaces `Object.defineProperty`, `Function.prototype.call` or
// `Math.floor`, or puts a `get` on Object.prototype, changes nothing Intl
// does. Descriptors and records have no prototype, loops over arrays are
// index loops, and no array is destructured or spread.
//
// deps: native, the natives over forge::intl (intl.rs); intrinsics, the
// exports of intrinsics.js.
export default ({ native, intrinsics }) => {
  let {
    ObjectConstructor,
    objectCreate,
    defineProperty,
    setPrototypeOf,
    apply,
    mathFloor,
    mathTrunc,
    mathMin,
    numberIsNaN,
    RangeErrorConstructor,
    TypeErrorConstructor,
    symbolToStringTag,
    stringIsWellFormed,
    dataDescriptor,
    append,
    record,
    defineMembers,
    toNumber,
    toString,
  } = intrinsics

  // The ToLength limit of a list's length.
  const MAX_SAFE_LENGTH = intrinsics.maxSafeInteger

  let Intl = {}

  // A data property of a built-in: writable, configurable, not enumerable.
  function defineValue(target, name, value) {
    defineProperty(target, name, dataDescriptor(value, true, false, true))
  }

  function defineToStringTag(prototype, tag) {
    defineProperty(prototype, symbolToStringTag, dataDescriptor(tag, false, false, true))
  }

  // A constructor's prototype property: not writable, not configurable.
  function lockPrototype(constructor) {
    let descriptor = objectCreate(null)
    descriptor.writable = false
    descriptor.configurable = false
    defineProperty(constructor, "prototype", descriptor)
  }

  // GetPrototypeFromConstructor's fallback: the engine made `target` with
  // %Object.prototype% when `newTarget.prototype` is no object; the
  // standard gives the constructor's own prototype then.
  function fixPrototype(target, newTarget, prototype) {
    if (!isObject(newTarget.prototype)) setPrototypeOf(target, prototype)
  }

  // Internal slots for an object a function constructor made: a private
  // field stamped onto it (the base class returns the object, so the
  // derived class's field lands on it). `has` is the brand check.
  function makeSlots() {
    class Stamp {
      constructor(target) {
        return target
      }
    }
    let read
    let test
    class Slots extends Stamp {
      #record
      constructor(target, record) {
        super(target)
        this.#record = record
      }
      static {
        read = (target) => target.#record
        test = (target) => typeof target === "object" && target !== null && #record in target
      }
    }
    return {
      set(target, record) {
        new Slots(target, record)
      },
      get: read,
      has: test,
    }
  }

  // Whether `text` holds no lone surrogate: what a native can take (a Rust
  // string is UTF-8). A tag, a subtag, a key or a zone with one is no
  // valid one, so each caller throws the RangeError of an invalid value.
  function wellFormed(text) {
    return apply(stringIsWellFormed, text, [])
  }

  // CanonicalizeUnicodeLocaleId of a tag, a RangeError for an invalid one.
  function canonicalizeTag(tag) {
    if (!wellFormed(tag))
      throw new RangeErrorConstructor(`Incorrect locale information provided: ${tag}`)
    return native.canonicalize(tag)
  }

  function contains(list, value) {
    for (let i = 0; i < list.length; i++) if (list[i] === value) return true
    return false
  }

  function isObject(value) {
    return (typeof value === "object" && value !== null) || typeof value === "function"
  }

  function leftOut(option, value) {
    return new RangeErrorConstructor(
      `${option} "${value}" is not in this build of Intl (en-US only)`,
    )
  }

  // CoerceOptionsToObject.
  function coerceOptionsToObject(options) {
    if (options === undefined) return objectCreate(null)
    return toObject(options)
  }

  function toObject(value) {
    if (value === undefined || value === null) {
      throw new TypeErrorConstructor("Cannot convert undefined or null to object")
    }
    return ObjectConstructor(value)
  }

  // GetOption: `type` is "string" or "boolean"; `values` an array or
  // undefined.
  function getOption(options, property, type, values, fallback) {
    let value = options[property]
    if (value === undefined) return fallback
    if (type === "boolean") {
      value = !!value
    } else {
      value = toString(value)
    }
    if (values !== undefined && !contains(values, value)) {
      throw new RangeErrorConstructor(`Value ${value} out of range for ${property}`)
    }
    return value
  }

  // DefaultNumberOption.
  function defaultNumberOption(value, minimum, maximum, fallback, property) {
    if (value === undefined) return fallback
    value = toNumber(value)
    if (numberIsNaN(value) || value < minimum || value > maximum) {
      throw new RangeErrorConstructor(`${property} value is out of range`)
    }
    return mathFloor(value)
  }

  // GetNumberOption.
  function getNumberOption(options, property, minimum, maximum, fallback) {
    return defaultNumberOption(options[property], minimum, maximum, fallback, property)
  }

  // A Unicode extension `type` option (calendar, numberingSystem) checked
  // as ECMA-402 checks it.
  function checkType(option, value) {
    if (!wellFormed(value)) throw new RangeErrorConstructor(`Invalid ${option}: ${value}`)
    native.checkType(option, value)
  }

  function toLength(value) {
    let length = mathTrunc(toNumber(value))
    if (!(length > 0)) return 0
    return mathMin(length, MAX_SAFE_LENGTH)
  }

  // CanonicalizeLocaleList.
  function canonicalizeLocaleList(locales) {
    if (locales === undefined) return []
    let seen = []
    // The tags already in `seen`, a record so the dedupe is one lookup.
    let had = record()
    let list = typeof locales === "string" ? [locales] : toObject(locales)
    let length = toLength(list.length)
    for (let k = 0; k < length; k++) {
      if (!(k in list)) continue
      let value = list[k]
      if (typeof value !== "string" && !isObject(value)) {
        throw new TypeErrorConstructor("Language tags must be strings or objects")
      }
      let tag = canonicalizeTag(toString(value))
      if (had[tag] !== true) {
        had[tag] = true
        append(seen, tag)
      }
    }
    return seen
  }

  // ResolveLocale over the natives: `keys` the relevant extension keys,
  // `values` the option values for them (undefined, null or a string).
  function resolveLocale(requested, keys, values) {
    return native.resolve(requested, keys, values)
  }

  // SupportedLocales: the static supportedLocalesOf of every constructor.
  function supportedLocalesOf(locales, options) {
    let requested = canonicalizeLocaleList(locales)
    options = coerceOptionsToObject(options)
    readLocaleMatcher(options)
    return native.supportedLocales(requested)
  }

  // A constructor's static supportedLocalesOf, its length 1.
  function defineSupportedLocalesOf(constructor) {
    defineMembers(constructor, {
      supportedLocalesOf(locales, options = undefined) {
        return supportedLocalesOf(locales, options)
      },
    })
  }

  // The localeMatcher option every constructor reads first.
  function readLocaleMatcher(options) {
    return getOption(options, "localeMatcher", "string", ["lookup", "best fit"], "best fit")
  }

  // The Intl object.

  defineMembers(Intl, {
    getCanonicalLocales(locales) {
      return canonicalizeLocaleList(locales)
    },
  })
  defineToStringTag(Intl, "Intl")

  return {
    Intl,
    fixPrototype,
    defineValue,
    defineToStringTag,
    defineSupportedLocalesOf,
    lockPrototype,
    makeSlots,
    wellFormed,
    leftOut,
    coerceOptionsToObject,
    getOption,
    getNumberOption,
    checkType,
    canonicalizeLocaleList,
    resolveLocale,
    readLocaleMatcher,
  }
}
