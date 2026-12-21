// The W3C Web Cryptography API's Crypto, SubtleCrypto and CryptoKey, and
// the `crypto` global's object. A per-engine source (plugins/js_source.rs),
// built once per context by crypto.rs, which installs the three classes as
// globals and `crypto` as the global's data property. This source is Web
// IDL's side: the brand checks, the argument conversions, the normalization
// of an algorithm (section 18.4.4) over the table forge::crypto keeps
// (`lookup`), the CryptoKey with its cached algorithm and usages, and the
// promises. The operations are natives over forge::crypto that run at
// once: a promise method returns a promise that is already settled, and
// every failure rejects it.
//
// Left out: see packages/flux-types/standards/crypto.d.ts.
//
// deps: the natives (crypto.rs): lookup(op, name, api), the registration
// of an algorithm ({ name, members: [[key, type, required]] });
// fillRandom(array); randomUUID(); digest(algorithm, bytes);
// generateKey(algorithm, extractable, usages), its key handles;
// importKey(format, data, algorithm, extractable, usages);
// exportKey(format, handle); sign(algorithm, handle, bytes);
// verify(algorithm, handle, signature, bytes). keyUsages and keyFormats,
// the values of the KeyUsage and KeyFormat enums. DOMException, the
// engine's class. webidl, the exports of webidl.js.
export default ({
  webidl,
  lookup,
  fillRandom,
  randomUUID,
  digest,
  generateKey,
  importKey,
  exportKey,
  sign,
  verify,
  keyUsages,
  keyFormats,
  DOMException,
}) => {
  let {
    INSPECT,
    isObject,
    brand,
    promised,
    required,
    webIdl,
    dictionary,
    sequence,
    toDOMString,
    toEnum,
    toEnforcedUnsignedLong,
    isArrayBufferView,
    isBufferSource,
    isRefusedBuffer,
    viewBytes,
  } = webidl

  // The token only this source holds: the constructors take it, so an app
  // cannot make a Crypto, a SubtleCrypto or a CryptoKey.
  const INTERNAL = {}
  // The Web IDL types of an algorithm's members, as the table names them.
  const DOM_STRING = "DOMString"
  const UNSIGNED_LONG = "unsigned long"
  const HASH_ALGORITHM = "HashAlgorithmIdentifier"
  // The JsonWebKey members in Web IDL's (lexicographic) order, each with
  // its type and whether it is kept: every member is converted, as Web IDL
  // converts a dictionary, and RSA's (no algorithm here takes them) are
  // dropped after.
  const JWK_STRING = "DOMString"
  const JWK_BOOLEAN = "boolean"
  const JWK_STRINGS = "sequence<DOMString>"
  const JWK_PRIMES = "sequence<RsaOtherPrimesInfo>"
  const JWK_MEMBERS = [
    ["alg", JWK_STRING, true],
    ["crv", JWK_STRING, true],
    ["d", JWK_STRING, true],
    ["dp", JWK_STRING, false],
    ["dq", JWK_STRING, false],
    ["e", JWK_STRING, false],
    ["ext", JWK_BOOLEAN, true],
    ["k", JWK_STRING, true],
    ["key_ops", JWK_STRINGS, true],
    ["kty", JWK_STRING, true],
    ["n", JWK_STRING, false],
    ["oth", JWK_PRIMES, false],
    ["p", JWK_STRING, false],
    ["q", JWK_STRING, false],
    ["qi", JWK_STRING, false],
    ["use", JWK_STRING, true],
    ["x", JWK_STRING, true],
    ["y", JWK_STRING, true],
  ]
  // The members of an RsaOtherPrimesInfo, in order.
  const OTHER_PRIME_MEMBERS = ["d", "r", "t"]

  let resolve = Promise.resolve.bind(Promise)

  // -- Normalizing an algorithm (section 18.4.4) --

  // `algorithm` (an AlgorithmIdentifier) for `op`, as a record of the
  // canonical name and the converted members, a HashAlgorithmIdentifier
  // member as its normalized digest's name. An unknown name is a
  // NotSupportedError (from `lookup`), a missing required member a
  // TypeError.
  function normalize(op, algorithm, api) {
    if (!isObject(algorithm)) return normalizeDictionary(op, toDOMString(algorithm), undefined, api)
    let name = algorithm.name
    if (name === undefined) throw new TypeError(`${api}: the algorithm has no name`)
    return normalizeDictionary(op, toDOMString(name), algorithm, api)
  }

  function normalizeDictionary(op, name, dict, api) {
    let registration = lookup(op, name, api)
    // The conversion to the registered dictionary reads the inherited
    // `name` again, then the members in order.
    if (dict !== undefined) {
      let again = dict.name
      if (again === undefined) throw new TypeError(`${api}: the algorithm has no name`)
      toDOMString(again)
    }
    let result = { __proto__: null, name: registration.name }
    let members = registration.members
    for (let i = 0; i < members.length; i++) {
      let key = members[i][0]
      let type = members[i][1]
      let value = dict === undefined ? undefined : dict[key]
      if (value === undefined) {
        if (members[i][2]) throw new TypeError(`${api}: the algorithm's ${key} is required`)
        continue
      }
      if (type === DOM_STRING) result[key] = toDOMString(value)
      else if (type === UNSIGNED_LONG) result[key] = toEnforcedUnsignedLong(value, api)
      else result[key] = isObject(value) ? value : toDOMString(value)
    }
    for (let i = 0; i < members.length; i++) {
      let key = members[i][0]
      if (members[i][1] === HASH_ALGORITHM && result[key] !== undefined)
        result[key] = normalize("digest", result[key], api).name
    }
    return result
  }

  // An operation no algorithm here has: its normalization is a
  // NotSupportedError, and so is the operation should the table ever know
  // an algorithm for it.
  function unsupported(op, algorithm, api) {
    normalize(op, algorithm, api)
    throw new DOMException(`${api}: no algorithm is supported for ${op}`, "NotSupportedError")
  }

  // -- Argument conversions --

  // A CryptoKey argument, as its handle.
  function handleOf(value, api, what) {
    if (!isObject(value) || !isKey(value))
      throw new TypeError(`${api}: the ${what} is not a CryptoKey`)
    return keyHandle(value)
  }

  // A BufferSource argument.
  function checkBufferSource(value, api, what) {
    if (!isBufferSource(value)) throw new TypeError(`${api}: the ${what} is not a BufferSource`)
  }

  // A sequence<KeyUsage> argument.
  function usagesOf(value, api) {
    return sequence(value, api, "key usages", (item) => toEnum(item, keyUsages, api, "key usage"))
  }

  // An RsaOtherPrimesInfo dictionary, converted (and then dropped).
  function toOtherPrime(value, api) {
    let dict = dictionary(value, api, "oth entry")
    for (let i = 0; i < OTHER_PRIME_MEMBERS.length; i++) {
      let member = dict[OTHER_PRIME_MEMBERS[i]]
      if (member !== undefined) toDOMString(member)
    }
  }

  // A JsonWebKey dictionary argument, as a record of the members it has
  // that a key here can use.
  function toJsonWebKey(value, api) {
    let dict = dictionary(value, api, "key data")
    let jwk = { __proto__: null }
    for (let i = 0; i < JWK_MEMBERS.length; i++) {
      let key = JWK_MEMBERS[i][0]
      let type = JWK_MEMBERS[i][1]
      let member = dict[key]
      if (member === undefined) continue
      let converted
      if (type === JWK_STRING) converted = toDOMString(member)
      else if (type === JWK_BOOLEAN) converted = !!member
      else if (type === JWK_STRINGS) converted = sequence(member, api, key, toDOMString)
      else converted = sequence(member, api, key, (item) => toOtherPrime(item, api))
      if (JWK_MEMBERS[i][2]) jwk[key] = converted
    }
    return jwk
  }

  // -- CryptoKey --

  // Set by the classes' static blocks: the private fields stay private.
  let isKey
  let keyHandle
  let isSubtle
  let isCrypto

  class CryptoKey {
    #handle
    #type
    #extractable
    #algorithm
    #usages

    constructor(token = undefined, handle = undefined) {
      if (token !== INTERNAL) throw new TypeError("Illegal constructor")
      this.#handle = handle
      this.#type = handle.type
      this.#extractable = handle.extractable
      // The objects `algorithm` and `usages` return, made once
      // ([[algorithm_cached]], [[usages_cached]]): an app that changes them
      // changes no key.
      this.#algorithm = handle.algorithm
      this.#usages = handle.usages
    }

    get type() {
      brand(this, isKey, "CryptoKey.type")
      return this.#type
    }

    get extractable() {
      brand(this, isKey, "CryptoKey.extractable")
      return this.#extractable
    }

    get algorithm() {
      brand(this, isKey, "CryptoKey.algorithm")
      return this.#algorithm
    }

    get usages() {
      brand(this, isKey, "CryptoKey.usages")
      return this.#usages
    }

    [INSPECT]() {
      brand(this, isKey, "CryptoKey")
      return {
        type: this.#type,
        extractable: this.#extractable,
        algorithm: this.#algorithm,
        usages: this.#usages,
      }
    }

    static {
      isKey = (value) => #handle in value
      keyHandle = (key) => key.#handle
    }
  }
  webIdl(CryptoKey, "CryptoKey")

  // A key handle from a native as a CryptoKey.
  let keyOf = (handle) => new CryptoKey(INTERNAL, handle)

  // -- SubtleCrypto --

  class SubtleCrypto {
    #brand

    constructor(token = undefined) {
      if (token !== INTERNAL) throw new TypeError("Illegal constructor")
      this.#brand = true
    }

    encrypt(algorithm, key, data) {
      return promised(() => {
        let api = "SubtleCrypto.encrypt"
        brand(this, isSubtle, api)
        required(arguments.length, 3, api)
        handleOf(key, api, "key")
        checkBufferSource(data, api, "data")
        return unsupported("encrypt", algorithm, api)
      })
    }

    decrypt(algorithm, key, data) {
      return promised(() => {
        let api = "SubtleCrypto.decrypt"
        brand(this, isSubtle, api)
        required(arguments.length, 3, api)
        handleOf(key, api, "key")
        checkBufferSource(data, api, "data")
        return unsupported("decrypt", algorithm, api)
      })
    }

    sign(algorithm, key, data) {
      return promised(() => {
        let api = "SubtleCrypto.sign"
        brand(this, isSubtle, api)
        required(arguments.length, 3, api)
        let handle = handleOf(key, api, "key")
        checkBufferSource(data, api, "data")
        let normalized = normalize("sign", algorithm, api)
        return resolve(sign(normalized, handle, viewBytes(data)))
      })
    }

    verify(algorithm, key, signature, data) {
      return promised(() => {
        let api = "SubtleCrypto.verify"
        brand(this, isSubtle, api)
        required(arguments.length, 4, api)
        let handle = handleOf(key, api, "key")
        checkBufferSource(signature, api, "signature")
        checkBufferSource(data, api, "data")
        let normalized = normalize("verify", algorithm, api)
        return resolve(verify(normalized, handle, viewBytes(signature), viewBytes(data)))
      })
    }

    digest(algorithm, data) {
      return promised(() => {
        let api = "SubtleCrypto.digest"
        brand(this, isSubtle, api)
        required(arguments.length, 2, api)
        checkBufferSource(data, api, "data")
        let normalized = normalize("digest", algorithm, api)
        return resolve(digest(normalized, viewBytes(data)))
      })
    }

    generateKey(algorithm, extractable, keyUsages) {
      return promised(() => {
        let api = "SubtleCrypto.generateKey"
        brand(this, isSubtle, api)
        required(arguments.length, 3, api)
        let isExtractable = !!extractable
        let usages = usagesOf(keyUsages, api)
        let normalized = normalize("generateKey", algorithm, api)
        let handles = generateKey(normalized, isExtractable, usages)
        if (handles.length === 1) return resolve(keyOf(handles[0]))
        // A CryptoKeyPair, its members in Web IDL's order.
        return resolve({ privateKey: keyOf(handles[1]), publicKey: keyOf(handles[0]) })
      })
    }

    deriveKey(algorithm, baseKey, derivedKeyType, extractable, keyUsages) {
      return promised(() => {
        let api = "SubtleCrypto.deriveKey"
        brand(this, isSubtle, api)
        required(arguments.length, 5, api)
        handleOf(baseKey, api, "base key")
        usagesOf(keyUsages, api)
        return unsupported("deriveKey", algorithm, api)
      })
    }

    deriveBits(algorithm, baseKey, length = null) {
      return promised(() => {
        let api = "SubtleCrypto.deriveBits"
        brand(this, isSubtle, api)
        required(arguments.length, 2, api)
        handleOf(baseKey, api, "base key")
        if (length !== undefined && length !== null) toEnforcedUnsignedLong(length, api)
        return unsupported("deriveBits", algorithm, api)
      })
    }

    importKey(format, keyData, algorithm, extractable, keyUsages) {
      return promised(() => {
        let api = "SubtleCrypto.importKey"
        brand(this, isSubtle, api)
        required(arguments.length, 5, api)
        let keyFormat = toEnum(format, keyFormats, api, "key format")
        // (BufferSource or JsonWebKey): a resizable buffer, a view of a
        // shared or a resizable one, and a primitive are neither.
        let jwk
        if (!isBufferSource(keyData)) {
          if (
            isRefusedBuffer(keyData) ||
            (keyData !== undefined && keyData !== null && !isObject(keyData))
          )
            throw new TypeError(`${api}: the key data is neither a BufferSource nor a JsonWebKey`)
          jwk = toJsonWebKey(keyData, api)
        }
        let isExtractable = !!extractable
        let usages = usagesOf(keyUsages, api)
        let normalized = normalize("importKey", algorithm, api)
        let data
        if (keyFormat === "jwk") {
          if (jwk === undefined) throw new TypeError(`${api}: a "jwk" import takes a JsonWebKey`)
          data = jwk
        } else {
          if (jwk !== undefined)
            throw new TypeError(`${api}: a "${keyFormat}" import takes a BufferSource`)
          data = viewBytes(keyData)
        }
        return resolve(keyOf(importKey(keyFormat, data, normalized, isExtractable, usages)))
      })
    }

    exportKey(format, key) {
      return promised(() => {
        let api = "SubtleCrypto.exportKey"
        brand(this, isSubtle, api)
        required(arguments.length, 2, api)
        let keyFormat = toEnum(format, keyFormats, api, "key format")
        let handle = handleOf(key, api, "key")
        return resolve(exportKey(keyFormat, handle))
      })
    }

    wrapKey(format, key, wrappingKey, wrapAlgorithm) {
      return promised(() => {
        let api = "SubtleCrypto.wrapKey"
        brand(this, isSubtle, api)
        required(arguments.length, 4, api)
        toEnum(format, keyFormats, api, "key format")
        handleOf(key, api, "key")
        handleOf(wrappingKey, api, "wrapping key")
        return unsupported("wrapKey", wrapAlgorithm, api)
      })
    }

    unwrapKey(
      format,
      wrappedKey,
      unwrappingKey,
      unwrapAlgorithm,
      unwrappedKeyAlgorithm,
      extractable,
      keyUsages,
    ) {
      return promised(() => {
        let api = "SubtleCrypto.unwrapKey"
        brand(this, isSubtle, api)
        required(arguments.length, 7, api)
        toEnum(format, keyFormats, api, "key format")
        checkBufferSource(wrappedKey, api, "wrapped key")
        handleOf(unwrappingKey, api, "unwrapping key")
        usagesOf(keyUsages, api)
        return unsupported("unwrapKey", unwrapAlgorithm, api)
      })
    }

    static {
      isSubtle = (value) => #brand in value
    }
  }
  webIdl(SubtleCrypto, "SubtleCrypto")

  // -- Crypto --

  class Crypto {
    #subtle

    constructor(token = undefined) {
      if (token !== INTERNAL) throw new TypeError("Illegal constructor")
      this.#subtle = new SubtleCrypto(INTERNAL)
    }

    get subtle() {
      brand(this, isCrypto, "Crypto.subtle")
      return this.#subtle
    }

    // Fills `array` (one of the integer typed arrays, at most 65536 bytes)
    // with bytes of the OS random source, which nothing seeds, and returns
    // it.
    getRandomValues(array) {
      let api = "Crypto.getRandomValues"
      brand(this, isCrypto, api)
      required(arguments.length, 1, api)
      if (!isArrayBufferView(array))
        throw new TypeError(`${api}: the argument is not an ArrayBufferView`)
      fillRandom(array)
      return array
    }

    randomUUID() {
      brand(this, isCrypto, "Crypto.randomUUID")
      return randomUUID()
    }

    static {
      isCrypto = (value) => #subtle in value
    }
  }
  webIdl(Crypto, "Crypto")

  return { Crypto, SubtleCrypto, CryptoKey, crypto: new Crypto(INTERNAL) }
}
