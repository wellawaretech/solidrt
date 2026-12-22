// The intrinsics a standards source calls, captured when the context is set
// up, before any app code runs; and the few helpers built only on them. A
// source that takes these (as `deps.intrinsics`) is not changed by an app
// that later replaces `Object.defineProperty`, `Reflect.apply`,
// `Function.prototype.call`, `Math.floor` or an error constructor, or puts
// a `get`, a `value` or a setter on `Object.prototype` or
// `Array.prototype`: its descriptors and records have no prototype, and
// its arrays are filled with own data properties. A per-engine source
// (plugins/js_source.rs), built by intrinsics.rs; the Intl sources take it
// today, and any other standards source can.
//
// Not covered here, by design: a source's own loops over its own arrays
// are index loops, and it destructures no array (both read
// `Array.prototype[Symbol.iterator]`); an app's iterable is read with its
// own iterator, as the standards have it.
export default () => {
  let objectCreate = Object.create
  let objectHasOwn = Object.hasOwn
  let defineProperty = Object.defineProperty
  let getPrototypeOf = Object.getPrototypeOf
  let setPrototypeOf = Object.setPrototypeOf
  let getOwnPropertyDescriptor = Object.getOwnPropertyDescriptor
  let ObjectConstructor = Object
  let ownKeys = Reflect.ownKeys
  let apply = Reflect.apply

  // A property descriptor with no prototype, so a `get` or `value` an app
  // puts on Object.prototype does not read into it.
  function dataDescriptor(value, writable, enumerable, configurable) {
    let descriptor = objectCreate(null)
    descriptor.value = value
    descriptor.writable = writable
    descriptor.enumerable = enumerable
    descriptor.configurable = configurable
    return descriptor
  }

  // CreateDataPropertyOrThrow on a fresh object: an own data property, past
  // any setter an app put on a prototype.
  function put(target, key, value) {
    defineProperty(target, key, dataDescriptor(value, true, true, true))
  }

  // An array's next element as CreateArrayFromList defines it.
  function append(list, value) {
    put(list, list.length, value)
  }

  // A record: an object with no prototype, so nothing an app puts on
  // Object.prototype reads through as one of its fields.
  function record() {
    return objectCreate(null)
  }

  // A record with the own fields of `source` (a literal of the caller's).
  function recordFrom(source) {
    let result = objectCreate(null)
    let keys = ownKeys(source)
    for (let i = 0; i < keys.length; i++) result[keys[i]] = source[keys[i]]
    return result
  }

  // Copy the own members of `source` (methods and accessors) onto
  // `target`, not enumerable, as built-in methods are.
  function defineMembers(target, source) {
    let keys = ownKeys(source)
    for (let i = 0; i < keys.length; i++) {
      let own = getOwnPropertyDescriptor(source, keys[i])
      let descriptor = objectCreate(null)
      if (objectHasOwn(own, "value")) {
        descriptor.value = own.value
        descriptor.writable = true
      } else {
        descriptor.get = own.get
        descriptor.set = own.set
      }
      descriptor.enumerable = false
      descriptor.configurable = true
      defineProperty(target, keys[i], descriptor)
    }
  }

  // ToNumber: a BigInt and a Symbol throw, as the standards have it
  // (`Number()` converts a BigInt).
  function toNumber(value) {
    return +value
  }

  // ToString: a Symbol throws (`String()` describes it).
  function toString(value) {
    return `${value}`
  }

  return {
    objectCreate,
    defineProperty,
    getPrototypeOf,
    setPrototypeOf,
    getOwnPropertyDescriptor,
    ownKeys,
    apply,
    ObjectConstructor,
    mathFloor: Math.floor,
    mathTrunc: Math.trunc,
    mathMin: Math.min,
    mathMax: Math.max,
    mathAbs: Math.abs,
    numberIsNaN: Number.isNaN,
    numberIsFinite: Number.isFinite,
    maxSafeInteger: Number.MAX_SAFE_INTEGER,
    RangeErrorConstructor: RangeError,
    TypeErrorConstructor: TypeError,
    symbolToStringTag: Symbol.toStringTag,
    symbolToPrimitive: Symbol.toPrimitive,
    stringIsWellFormed: String.prototype.isWellFormed,
    stringToWellFormed: String.prototype.toWellFormed,
    dateValueOf: Date.prototype.valueOf,
    dateNow: Date.now,
    numberValueOf: Number.prototype.valueOf,
    bigintValueOf: BigInt.prototype.valueOf,
    dataDescriptor,
    put,
    append,
    record,
    recordFrom,
    defineMembers,
    toNumber,
    toString,
  }
}
