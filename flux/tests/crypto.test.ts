// The Web Crypto API: crypto.getRandomValues and randomUUID, the Crypto,
// SubtleCrypto and CryptoKey interfaces, the digests, and ECDSA P-256,
// P-384 and HMAC keys against the RFCs' vectors (RFC 6234, RFC 6979 A.2.5
// and A.2.6, RFC 7515 A.3, RFC 7517 A.1, RFC 4231); detached, shared and
// resizable buffers, and the bounds on outside input.
import { expect, test } from "flux:test"
import { detachedView } from "./common/detached"
import { rejection } from "./common/helpers"

// Web Crypto 10.1.1: the most bytes one getRandomValues call fills.
const MAX_RANDOM_BYTES = 65536
// The byte lengths of a P-256 key's exports.
const RAW_P256_BYTES = 65
const SPKI_P256_BYTES = 91
const PKCS8_P256_BYTES = 150
// An ECDSA P-256 signature: r and s, 32 bytes each.
const SIGNATURE_BYTES = 64
// A 32-byte value in base64url without padding.
const BASE64URL_32_BYTES = 43
// U+017F LATIN SMALL LETTER LONG S, which upper-cases to "S" outside ASCII.
const LONG_S = 0x17f

const ECDSA_KEY = { name: "ECDSA", namedCurve: "P-256" }
const ECDSA_SHA256 = { name: "ECDSA", hash: "SHA-256" }

let hex = (buf: ArrayBuffer | Uint8Array) =>
  Array.from(buf instanceof Uint8Array ? buf : new Uint8Array(buf))
    .map((b) => b.toString(16).padStart(2, "0"))
    .join("")

let unhex = (text: string) =>
  Uint8Array.from(text.match(/../g) ?? [], (pair) => Number.parseInt(pair, 16))

let utf8 = (text: string) => new TextEncoder().encode(text)

// A copy of `bytes` with the low bit of byte `at` flipped.
function flipped(bytes: ArrayBuffer | Uint8Array, at: number): Uint8Array {
  let copy = new Uint8Array(bytes).slice()
  copy[at] = (copy[at] ?? 0) ^ 1
  return copy
}

// A DOMException of `name`, the way a failure rejects.
async function expectDom(run: () => Promise<unknown>, name: string) {
  let error = await rejection(run)
  expect(error).toBeInstanceOf(DOMException)
  expect(error.name).toBe(name)
}

function expectDomThrow(run: () => unknown, name: string) {
  let error: any
  try {
    run()
  } catch (caught) {
    error = caught
  }
  expect(error).toBeInstanceOf(DOMException)
  expect(error.name).toBe(name)
}

async function expectTypeError(run: () => Promise<unknown>) {
  expect(await rejection(run)).toBeInstanceOf(TypeError)
}

async function generatePair(extractable: boolean): Promise<CryptoKeyPair> {
  return crypto.subtle.generateKey(ECDSA_KEY as EcKeyGenParams, extractable, ["sign", "verify"])
}

// -- getRandomValues and randomUUID --

test("getRandomValues fills each integer typed array in place and returns it", () => {
  let kinds = [
    Int8Array,
    Uint8Array,
    Uint8ClampedArray,
    Int16Array,
    Uint16Array,
    Int32Array,
    Uint32Array,
    BigInt64Array,
    BigUint64Array,
  ]
  for (let Kind of kinds) {
    let array = new Kind(64)
    let result = crypto.getRandomValues(array)
    expect(result).toBe(array)
    expect(Array.from(array as ArrayLike<number | bigint>).some((value) => value != 0)).toBe(true)
  }
})

test("getRandomValues fills only a view's own range", () => {
  let bytes = new Uint8Array(32)
  crypto.getRandomValues(new Uint8Array(bytes.buffer, 8, 16))
  expect(Array.from(bytes.subarray(0, 8))).toEqual([0, 0, 0, 0, 0, 0, 0, 0])
  expect(Array.from(bytes.subarray(24))).toEqual([0, 0, 0, 0, 0, 0, 0, 0])
  expect(bytes.subarray(8, 24).some((b) => b !== 0)).toBe(true)
})

test("getRandomValues refuses what is no integer array", () => {
  expectDomThrow(() => crypto.getRandomValues(new Float32Array(4) as any), "TypeMismatchError")
  expectDomThrow(() => crypto.getRandomValues(new Float64Array(4) as any), "TypeMismatchError")
  expectDomThrow(
    () => crypto.getRandomValues(new DataView(new ArrayBuffer(4)) as any),
    "TypeMismatchError",
  )
  for (let value of [new ArrayBuffer(4), [1, 2], 5, "abc", null]) {
    expect(() => crypto.getRandomValues(value as any)).toThrow(TypeError)
  }
  expect(() => (crypto.getRandomValues as any).call(crypto)).toThrow(TypeError)
  let shared = new Uint8Array(new SharedArrayBuffer(4))
  expect(() => crypto.getRandomValues(shared as any)).toThrow(TypeError)
})

test("getRandomValues fills at most 65536 bytes", () => {
  expect(crypto.getRandomValues(new Uint8Array(MAX_RANDOM_BYTES)).length).toBe(MAX_RANDOM_BYTES)
  expectDomThrow(
    () => crypto.getRandomValues(new Uint8Array(MAX_RANDOM_BYTES + 1)),
    "QuotaExceededError",
  )
  expectDomThrow(
    () => crypto.getRandomValues(new Uint32Array(MAX_RANDOM_BYTES / 4 + 1)),
    "QuotaExceededError",
  )
  let unbound = crypto.getRandomValues
  expect(() => unbound(new Uint8Array(1))).toThrow("Crypto.getRandomValues: Illegal invocation")
})

test("randomUUID is a version 4 UUID in lowercase hex", () => {
  let uuid = crypto.randomUUID()
  expect(/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(uuid)).toBe(
    true,
  )
  expect(crypto.randomUUID()).not.toBe(uuid)
})

// -- The interfaces --

test("Crypto, SubtleCrypto and CryptoKey are interfaces no app constructs", async () => {
  for (let Class of [CryptoKey, Crypto, SubtleCrypto] as unknown as (new () => unknown)[]) {
    expect(() => new Class()).toThrow(TypeError)
    expect(() => new Class()).toThrow("Illegal constructor")
  }
  expect(crypto).toBeInstanceOf(Crypto as unknown as abstract new () => Crypto)
  expect(crypto.subtle).toBe(crypto.subtle)
  expect(Object.prototype.toString.call(crypto)).toBe("[object Crypto]")
  expect(Object.prototype.toString.call(crypto.subtle)).toBe("[object SubtleCrypto]")
  let { privateKey } = await generatePair(false)
  expect(Object.prototype.toString.call(privateKey)).toBe("[object CryptoKey]")
  let methods = [
    "encrypt",
    "decrypt",
    "sign",
    "verify",
    "digest",
    "generateKey",
    "deriveKey",
    "deriveBits",
    "importKey",
    "exportKey",
    "wrapKey",
    "unwrapKey",
  ]
  for (let name of methods) {
    expect(typeof (crypto.subtle as any)[name]).toBe("function")
    expect(Object.keys(SubtleCrypto.prototype)).toContain(name)
  }
  // A failed brand check rejects; it does not throw.
  let digest = crypto.subtle.digest
  let pending = (digest as any).call({}, "SHA-256", new Uint8Array(0))
  expect(pending).toBeInstanceOf(Promise)
  await expect(pending).rejects.toThrow("SubtleCrypto.digest: Illegal invocation")
  let typeGetter = Object.getOwnPropertyDescriptor(CryptoKey.prototype, "type")
    ?.get as () => unknown
  expect(() => typeGetter.call({})).toThrow("CryptoKey.type: Illegal invocation")
})

// -- digest --

test("digest computes SHA-1 and the SHA-2 digests (RFC 6234)", async () => {
  let abc = utf8("abc")
  expect(hex(await crypto.subtle.digest("SHA-1", abc))).toBe(
    "a9993e364706816aba3e25717850c26c9cd0d89d",
  )
  let sha256 = await crypto.subtle.digest("SHA-256", abc)
  expect(sha256).toBeInstanceOf(ArrayBuffer)
  expect(hex(sha256)).toBe("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
  expect(hex(await crypto.subtle.digest({ name: "sha-384" }, abc.buffer as ArrayBuffer))).toBe(
    "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7",
  )
  expect(hex(await crypto.subtle.digest("SHA-512", abc)).slice(0, 16)).toBe("ddaf35a193617aba")
  // Any BufferSource: the view's own bytes.
  let wide = new Int16Array([0x6261, 0x63])
  let view = new DataView(new Uint8Array([0, 0x61, 0x62, 0x63, 0]).buffer, 1, 3)
  expect(hex(await crypto.subtle.digest("SHA-256", view))).toBe(hex(sha256))
  expect((await crypto.subtle.digest("SHA-256", wide)).byteLength).toBe(32)
})

test("digest rejects an unknown algorithm, a non-buffer and missing arguments", async () => {
  await expectDom(() => crypto.subtle.digest("MD5", new Uint8Array(0)), "NotSupportedError")
  // U+017F upper-cases to S outside ASCII: no match.
  await expectDom(
    () => crypto.subtle.digest(`${String.fromCodePoint(LONG_S)}ha-256`, new Uint8Array(0)),
    "NotSupportedError",
  )
  // @ts-expect-error a string is not bytes; the call has to say so at runtime too
  await expectTypeError(() => crypto.subtle.digest("SHA-256", "abc"))
  await expectTypeError(() => crypto.subtle.digest({} as Algorithm, new Uint8Array(0)))
  await expectTypeError(() => (crypto.subtle.digest as any).call(crypto.subtle, "SHA-256"))
})

// -- ECDSA keys --

test("generateKey makes an ECDSA pair as the standard says", async () => {
  let pair = await generatePair(false)
  expect(Object.keys(pair)).toEqual(["privateKey", "publicKey"])
  let { privateKey, publicKey } = pair
  expect(privateKey).toBeInstanceOf(CryptoKey as unknown as abstract new () => CryptoKey)
  expect(privateKey.type).toBe("private")
  expect(publicKey.type).toBe("public")
  expect(privateKey.extractable).toBe(false)
  expect(publicKey.extractable).toBe(true)
  expect(privateKey.usages).toEqual(["sign"])
  expect(publicKey.usages).toEqual(["verify"])
  expect(privateKey.algorithm).toEqual({ name: "ECDSA", namedCurve: "P-256" })
  // The same objects on every read, and changing them changes no key.
  expect(privateKey.algorithm).toBe(privateKey.algorithm)
  expect(privateKey.usages).toBe(privateKey.usages)
  privateKey.usages.push("verify")
  let signature = await crypto.subtle.sign(ECDSA_SHA256, privateKey, utf8("data"))
  expect(await crypto.subtle.verify(ECDSA_SHA256, publicKey, signature, utf8("data"))).toBe(true)
  await expectDom(
    () => crypto.subtle.verify(ECDSA_SHA256, privateKey, signature, utf8("data")),
    "InvalidAccessError",
  )
})

test("generateKey refuses usages a key cannot have", async () => {
  await expectDom(() => crypto.subtle.generateKey(ECDSA_KEY, true, ["encrypt"]), "SyntaxError")
  // The private key would have no usage.
  await expectDom(() => crypto.subtle.generateKey(ECDSA_KEY, true, ["verify"]), "SyntaxError")
  await expectTypeError(() => crypto.subtle.generateKey(ECDSA_KEY, true, ["fly" as KeyUsage]))
  // namedCurve is required; a name alone does not have it.
  await expectTypeError(() => crypto.subtle.generateKey("ECDSA", true, ["sign"]))
})

test("sign and verify round trip, and refuse what the key does not allow", async () => {
  let { privateKey, publicKey } = await generatePair(true)
  let data = utf8("the data")
  let signature = await crypto.subtle.sign(ECDSA_SHA256, privateKey, data)
  expect(signature.byteLength).toBe(SIGNATURE_BYTES)
  expect(await crypto.subtle.verify(ECDSA_SHA256, publicKey, signature, data)).toBe(true)
  expect(await crypto.subtle.verify(ECDSA_SHA256, publicKey, signature, utf8("the datb"))).toBe(
    false,
  )
  let tampered = flipped(signature, 10)
  expect(await crypto.subtle.verify(ECDSA_SHA256, publicKey, tampered, data)).toBe(false)
  expect(await crypto.subtle.verify(ECDSA_SHA256, publicKey, tampered.subarray(1), data)).toBe(
    false,
  )
  await expectDom(() => crypto.subtle.sign(ECDSA_SHA256, publicKey, data), "InvalidAccessError")
  let verifyOnly = await crypto.subtle.importKey(
    "jwk",
    await crypto.subtle.exportKey("jwk", publicKey),
    ECDSA_KEY,
    true,
    [],
  )
  await expectDom(
    () => crypto.subtle.verify(ECDSA_SHA256, verifyOnly, signature, data),
    "InvalidAccessError",
  )
  let hmac = await crypto.subtle.generateKey({ name: "HMAC", hash: "SHA-256" }, true, ["sign"])
  await expectDom(() => crypto.subtle.sign(ECDSA_SHA256, hmac, data), "InvalidAccessError")
  await expectDom(
    () =>
      crypto.subtle.sign(
        { name: "ECDSA", hash: "SHA-1" } as unknown as EcdsaParams,
        privateKey,
        data,
      ),
    "NotSupportedError",
  )
  await expectTypeError(() => crypto.subtle.sign(ECDSA_SHA256, {} as CryptoKey, data))
})

// RFC 7515 A.3: the ES256 key and the signature over the JWS Signing Input.
const RFC7515_JWK = {
  kty: "EC",
  crv: "P-256",
  x: "f83OJ3D2xF1Bg8vub9tLe1gHMzV76e8Tus9uPHvRVEU",
  y: "x_FEzRu9m36HLN_tue659LNpXW6pCyStikYjKIWI5a0",
  d: "jpsQnnGQmL-YBIffH1136cspYG6-0iY7X1fCE9-E9LI",
}
const RFC7515_SIGNING_INPUT =
  "eyJhbGciOiJFUzI1NiJ9.eyJpc3MiOiJqb2UiLA0KICJleHAiOjEzMDA4MTkzODAsDQogImh0dHA6Ly9leGFt" +
  "cGxlLmNvbS9pc19yb290Ijp0cnVlfQ"
const RFC7515_SIGNATURE =
  "DtEhU3ljbEg8L38VWAfUAqOyKAM6-Xx-F4GawxaepmXFCgfTjDxw5djxLa8ISlSApmWQxfKTUJqPP3-Kg6NU1Q"

// RFC 6979 A.2.5: the P-256 public key and the SHA-256 signature of
// "sample".
const RFC6979_UX = "60fed4ba255a9d31c961eb74c6356d68c049b8923b61fa6ce669622e60f29fb6"
const RFC6979_UY = "7903fe1008b8bc99a41ae9e95628bc64f2f1b20c2d7e9f5177a3c294d4462299"
const RFC6979_SAMPLE_RS =
  "efd48b2aacb6a8fd1140dd9cd45e81d69d2c877b56aaf991c34d0ea84eaf3716" +
  "f7cb1c942d657c41d436c7a1b6e29f65f3e900dbb9aff4064dc4ab2f843acda8"

let base64url = (text: string) =>
  Uint8Array.from(atob(text.replace(/-/g, "+").replace(/_/g, "/")), (c) => c.charCodeAt(0))

test("the RFC 7515 A.3 and RFC 6979 A.2.5 signatures verify", async () => {
  let { d: _, ...publicJwk } = RFC7515_JWK
  let jose = await crypto.subtle.importKey("jwk", publicJwk, ECDSA_KEY, true, ["verify"])
  let signature = base64url(RFC7515_SIGNATURE)
  expect(
    await crypto.subtle.verify(ECDSA_SHA256, jose, signature, utf8(RFC7515_SIGNING_INPUT)),
  ).toBe(true)
  let raw = unhex(`04${RFC6979_UX}${RFC6979_UY}`)
  let rfc6979 = await crypto.subtle.importKey("raw", raw, ECDSA_KEY, true, ["verify"])
  expect(
    await crypto.subtle.verify(ECDSA_SHA256, rfc6979, unhex(RFC6979_SAMPLE_RS), utf8("sample")),
  ).toBe(true)
})

test("a JWK export has the RFC 7517 shape", async () => {
  let { privateKey, publicKey } = await generatePair(true)
  let jwk = await crypto.subtle.exportKey("jwk", publicKey)
  expect(Object.keys(jwk)).toEqual(["crv", "ext", "key_ops", "kty", "x", "y"])
  expect(jwk.kty).toBe("EC")
  expect(jwk.crv).toBe("P-256")
  expect(jwk.ext).toBe(true)
  expect(jwk.key_ops).toEqual(["verify"])
  for (let member of [jwk.x, jwk.y]) {
    expect(member?.length).toBe(BASE64URL_32_BYTES)
    expect(/^[A-Za-z0-9_-]+$/.test(member ?? "")).toBe(true)
  }
  let secret = await crypto.subtle.exportKey("jwk", privateKey)
  expect(Object.keys(secret)).toEqual(["crv", "d", "ext", "key_ops", "kty", "x", "y"])
  expect(secret.d?.length).toBe(BASE64URL_32_BYTES)
  expect(secret.key_ops).toEqual(privateKey.usages)
})

test("a JWK import checks use, key_ops, ext and the key type", async () => {
  // RFC 7517 A.1: an EC public key for encryption ("use": "enc").
  let encryption = {
    kty: "EC",
    crv: "P-256",
    x: "MKBCTNIcKUSDii11ySs3526iDZ8AiTo7Tu6KPAqv7D4",
    y: "4Etl6SRW2YiLUrN5vfvVHuhp7x8PxltmWWlbbM4IFyM",
    use: "enc",
    kid: "1",
  }
  await expectDom(
    () => crypto.subtle.importKey("jwk", encryption, ECDSA_KEY, true, ["verify"]),
    "DataError",
  )
  let { use: _, ...plain } = encryption
  await crypto.subtle.importKey("jwk", plain, ECDSA_KEY, true, ["verify"])
  await expectDom(
    () => crypto.subtle.importKey("jwk", plain, ECDSA_KEY, true, ["sign"]),
    "SyntaxError",
  )
  await expectDom(
    () =>
      crypto.subtle.importKey("jwk", { ...plain, key_ops: ["sign"] }, ECDSA_KEY, true, ["verify"]),
    "DataError",
  )
  await expectDom(
    () => crypto.subtle.importKey("jwk", { ...plain, ext: false }, ECDSA_KEY, true, ["verify"]),
    "DataError",
  )
  await expectDom(
    () => crypto.subtle.importKey("jwk", { ...plain, kty: "RSA" }, ECDSA_KEY, true, []),
    "DataError",
  )
  await expectDom(
    () => crypto.subtle.importKey("jwk", { ...plain, alg: "ES384" }, ECDSA_KEY, true, []),
    "DataError",
  )
  // A JWK for a format that takes bytes, and bytes for "jwk".
  await expectTypeError(() =>
    crypto.subtle.importKey("raw", plain as unknown as BufferSource, ECDSA_KEY, true, []),
  )
  await expectTypeError(() =>
    crypto.subtle.importKey(
      "jwk",
      new Uint8Array(65) as unknown as JsonWebKey,
      ECDSA_KEY,
      true,
      [],
    ),
  )
  await expectTypeError(() =>
    crypto.subtle.importKey("der" as KeyFormat as "raw", new Uint8Array(65), ECDSA_KEY, true, []),
  )
})

test("spki, raw and pkcs8 round trip, and each key exports only its own formats", async () => {
  let { privateKey, publicKey } = await generatePair(true)
  let raw = await crypto.subtle.exportKey("raw", publicKey)
  let spki = await crypto.subtle.exportKey("spki", publicKey)
  let pkcs8 = await crypto.subtle.exportKey("pkcs8", privateKey)
  expect(raw.byteLength).toBe(RAW_P256_BYTES)
  expect(spki.byteLength).toBe(SPKI_P256_BYTES)
  expect(pkcs8.byteLength).toBe(PKCS8_P256_BYTES)
  let fromSpki = await crypto.subtle.importKey("spki", spki, ECDSA_KEY, true, ["verify"])
  let fromRaw = await crypto.subtle.importKey("raw", raw, ECDSA_KEY, true, ["verify"])
  let fromPkcs8 = await crypto.subtle.importKey("pkcs8", pkcs8, ECDSA_KEY, true, ["sign"])
  expect(hex(await crypto.subtle.exportKey("raw", fromSpki))).toBe(hex(raw))
  expect(hex(await crypto.subtle.exportKey("spki", fromRaw))).toBe(hex(spki))
  expect(hex(await crypto.subtle.exportKey("pkcs8", fromPkcs8))).toBe(hex(pkcs8))
  let signature = await crypto.subtle.sign(ECDSA_SHA256, fromPkcs8, utf8("x"))
  expect(await crypto.subtle.verify(ECDSA_SHA256, fromSpki, signature, utf8("x"))).toBe(true)
  await expectDom(() => crypto.subtle.exportKey("raw", privateKey), "InvalidAccessError")
  await expectDom(() => crypto.subtle.exportKey("spki", privateKey), "InvalidAccessError")
  await expectDom(() => crypto.subtle.exportKey("pkcs8", publicKey), "InvalidAccessError")
  await expectDom(
    () => crypto.subtle.importKey("spki", spki, ECDSA_KEY, true, ["sign"]),
    "SyntaxError",
  )
})

test("a non-extractable key exports in no format; its pair's public key does", async () => {
  let { privateKey, publicKey } = await generatePair(false)
  for (let format of ["raw", "spki", "pkcs8", "jwk"] as const) {
    await expectDom(
      () => crypto.subtle.exportKey(format as "raw", privateKey),
      "InvalidAccessError",
    )
  }
  expect((await crypto.subtle.exportKey("raw", publicKey)).byteLength).toBe(RAW_P256_BYTES)
})

test("other algorithms, curves and operations are NotSupportedError", async () => {
  let { privateKey, publicKey } = await generatePair(true)
  for (let name of ["RSA-PSS", "AES-GCM", "ECDH", "Ed25519", "foo"]) {
    await expectDom(
      () => crypto.subtle.generateKey({ name } as Algorithm, true, ["sign"]),
      "NotSupportedError",
    )
  }
  for (let namedCurve of ["P-521", "curve25519"]) {
    let algorithm = { name: "ECDSA", namedCurve } as unknown as EcKeyGenParams
    await expectDom(() => crypto.subtle.generateKey(algorithm, true, ["sign"]), "NotSupportedError")
    let raw = await crypto.subtle.exportKey("raw", publicKey)
    await expectDom(
      () => crypto.subtle.importKey("raw", raw, algorithm, true, []),
      "NotSupportedError",
    )
  }
  let data = new Uint8Array(4)
  await expectDom(() => crypto.subtle.encrypt("AES-GCM", publicKey, data), "NotSupportedError")
  await expectDom(() => crypto.subtle.decrypt("AES-GCM", privateKey, data), "NotSupportedError")
  await expectDom(() => crypto.subtle.deriveBits("ECDH", privateKey, 256), "NotSupportedError")
  await expectDom(
    () => crypto.subtle.deriveKey("ECDH", privateKey, "AES-GCM", true, ["encrypt"]),
    "NotSupportedError",
  )
  await expectDom(
    () => crypto.subtle.wrapKey("raw", publicKey, privateKey, "AES-KW"),
    "NotSupportedError",
  )
  await expectDom(
    () => crypto.subtle.unwrapKey("raw", data, privateKey, "AES-KW", "ECDSA", true, ["verify"]),
    "NotSupportedError",
  )
  // The arguments convert first: a key that is none is a TypeError.
  await expectTypeError(() => crypto.subtle.encrypt("AES-GCM", {} as CryptoKey, data))
})

test("a key kept as JWK signs after a restart, and stays non-extractable", async () => {
  let pair = await generatePair(true)
  let savedPrivate = JSON.stringify(await crypto.subtle.exportKey("jwk", pair.privateKey))
  let savedPublic = JSON.stringify(await crypto.subtle.exportKey("jwk", pair.publicKey))
  let signer = await crypto.subtle.importKey("jwk", JSON.parse(savedPrivate), ECDSA_KEY, false, [
    "sign",
  ])
  let verifier = await crypto.subtle.importKey("jwk", JSON.parse(savedPublic), ECDSA_KEY, true, [
    "verify",
  ])
  expect(signer.extractable).toBe(false)
  let signature = await crypto.subtle.sign(ECDSA_SHA256, signer, utf8("request"))
  expect(await crypto.subtle.verify(ECDSA_SHA256, verifier, signature, utf8("request"))).toBe(true)
  await expectDom(() => crypto.subtle.exportKey("jwk", signer), "InvalidAccessError")
})

test("an invalid point is a DataError; a compressed point and a bare PKCS#8 scalar import", async () => {
  let raw = new Uint8Array(
    await crypto.subtle.exportKey("raw", (await generatePair(true)).publicKey),
  )
  let offCurve = flipped(raw, RAW_P256_BYTES - 1)
  await expectDom(() => crypto.subtle.importKey("raw", offCurve, ECDSA_KEY, true, []), "DataError")
  let spkiPrefix = unhex("3059301306072a8648ce3d020106082a8648ce3d030107034200")
  let spki = new Uint8Array([...spkiPrefix, ...offCurve])
  await expectDom(() => crypto.subtle.importKey("spki", spki, ECDSA_KEY, true, []), "DataError")
  let { d: _, ...publicJwk } = RFC7515_JWK
  let badJwk = { ...publicJwk, y: publicJwk.x }
  await expectDom(() => crypto.subtle.importKey("jwk", badJwk, ECDSA_KEY, true, []), "DataError")

  let compressed = new Uint8Array([
    2 + ((raw[RAW_P256_BYTES - 1] ?? 0) & 1),
    ...raw.subarray(1, 33),
  ])
  let key = await crypto.subtle.importKey("raw", compressed, ECDSA_KEY, true, ["verify"])
  expect(hex(await crypto.subtle.exportKey("raw", key))).toBe(hex(raw))

  // A PrivateKeyInfo whose ECPrivateKey holds RFC 6979's scalar alone.
  let scalarOnly = unhex(
    "3041020100301306072a8648ce3d020106082a8648ce3d030107042730250201010420" +
      "c9afa9d845ba75166b5c215767b1d6934e50c3db36e89b127b8a622b120f6721",
  )
  let fromScalar = await crypto.subtle.importKey("pkcs8", scalarOnly, ECDSA_KEY, true, ["sign"])
  let jwk = await crypto.subtle.exportKey("jwk", fromScalar)
  expect(hex(base64url(jwk.x ?? ""))).toBe(RFC6979_UX)
  expect(hex(base64url(jwk.y ?? ""))).toBe(RFC6979_UY)
})

// -- HMAC --

test("HMAC signs the RFC 4231 vector and checks the tag", async () => {
  // RFC 4231 section 4.3, test case 2.
  let key = await crypto.subtle.importKey(
    "raw",
    utf8("Jefe"),
    { name: "HMAC", hash: "SHA-256" },
    true,
    ["sign", "verify"],
  )
  expect(key.type).toBe("secret")
  expect(key.algorithm).toEqual({ name: "HMAC", hash: { name: "SHA-256" }, length: 32 })
  let data = utf8("what do ya want for nothing?")
  let tag = await crypto.subtle.sign("HMAC", key, data)
  expect(hex(tag)).toBe("5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843")
  expect(await crypto.subtle.verify("HMAC", key, tag, data)).toBe(true)
  expect(await crypto.subtle.verify("HMAC", key, flipped(tag, 0), data)).toBe(false)
})

test("HMAC keys generate at the hash's block size and export as JWK", async () => {
  let lengths: [string, number][] = [
    ["SHA-1", 512],
    ["SHA-256", 512],
    ["SHA-384", 1024],
    ["SHA-512", 1024],
  ]
  for (let [hash, bits] of lengths) {
    let key = await crypto.subtle.generateKey({ name: "HMAC", hash }, true, ["sign"])
    expect((key.algorithm as HmacKeyAlgorithm).length).toBe(bits)
    expect((await crypto.subtle.exportKey("raw", key)).byteLength * 8).toBe(bits)
  }
  let key = await crypto.subtle.importKey(
    "raw",
    utf8("Jefe"),
    { name: "HMAC", hash: "SHA-256" },
    true,
    ["sign", "verify"],
  )
  let jwk = await crypto.subtle.exportKey("jwk", key)
  expect(Object.keys(jwk)).toEqual(["alg", "ext", "k", "key_ops", "kty"])
  expect(jwk).toEqual({
    alg: "HS256",
    ext: true,
    k: "SmVmZQ",
    key_ops: ["sign", "verify"],
    kty: "oct",
  })
  await expectDom(
    () => crypto.subtle.importKey("jwk", jwk, { name: "HMAC", hash: "SHA-384" }, true, ["sign"]),
    "DataError",
  )
  await expectDom(
    () => crypto.subtle.generateKey({ name: "HMAC", hash: "SHA-256", length: 0 }, true, ["sign"]),
    "OperationError",
  )
  await expectDom(() => crypto.subtle.exportKey("spki", key), "NotSupportedError")
})

// -- P-384 and the SHA-2 hashes --

// RFC 6979 A.2.6: the P-384 key pair and the SHA-384 signature of
// "sample".
const A26_X =
  "6b9d3dad2e1b8c1c05b19875b6659f4de23c3b667bf297ba9aa47740787137d896d5724e4c70a825f872c9ea60d2edf5"
const A26_UX =
  "ec3a4e415b4e19a4568618029f427fa5da9a8bc4ae92e02e06aae5286b300c64def8f0ea9055866064a254515480bc13"
const A26_UY =
  "8015d9b72d7d57244ea8ef9ac0c621896708a59367f9dfb9f54ca84b3f1c9db1288b231c3ae0d4fe7344fd2533264720"
const A26_SAMPLE_SHA384_RS =
  "94edbb92a5ecb8aad4736e56c691916b3f88140666ce9fa73d64c4ea95ad133c81a648152e44acf96e36dd1e80fabe46" +
  "99ef4aeb15f178cea1fe40db2603138f130e740a19624526203b6351d0a3a94fa329c145786e679e7b82c71a38628ac8"
// The byte lengths of a P-384 key's exports and signature.
const RAW_P384_BYTES = 97
const SPKI_P384_BYTES = 120
const PKCS8_P384_BYTES = 194
const P384_SIGNATURE_BYTES = 96

let base64urlOf = (bytes: Uint8Array) =>
  btoa(String.fromCharCode(...bytes))
    .replace(/\+/g, "-")
    .replace(/\//g, "_")
    .replace(/=+$/, "")

test("P-384 keys generate, sign, verify and export", async () => {
  let algorithm = { name: "ECDSA", namedCurve: "P-384" } as EcKeyGenParams
  let { privateKey, publicKey } = await crypto.subtle.generateKey(algorithm, true, [
    "sign",
    "verify",
  ])
  expect(publicKey.algorithm).toEqual({ name: "ECDSA", namedCurve: "P-384" })
  for (let hash of ["SHA-256", "SHA-384", "SHA-512"] as const) {
    let params = { name: "ECDSA", hash } as unknown as EcdsaParams
    let signature = await crypto.subtle.sign(params, privateKey, utf8("data"))
    expect(signature.byteLength).toBe(P384_SIGNATURE_BYTES)
    expect(await crypto.subtle.verify(params, publicKey, signature, utf8("data"))).toBe(true)
  }
  expect((await crypto.subtle.exportKey("raw", publicKey)).byteLength).toBe(RAW_P384_BYTES)
  expect((await crypto.subtle.exportKey("spki", publicKey)).byteLength).toBe(SPKI_P384_BYTES)
  expect((await crypto.subtle.exportKey("pkcs8", privateKey)).byteLength).toBe(PKCS8_P384_BYTES)
  // SHA-512 on P-256 as well.
  let p256 = await generatePair(false)
  let sha512 = { name: "ECDSA", hash: "SHA-512" } as unknown as EcdsaParams
  let signature = await crypto.subtle.sign(sha512, p256.privateKey, utf8("data"))
  expect(await crypto.subtle.verify(sha512, p256.publicKey, signature, utf8("data"))).toBe(true)
})

test("the RFC 6979 A.2.6 key imports as an ES384 JWK", async () => {
  let algorithm = { name: "ECDSA", namedCurve: "P-384" } as EcKeyImportParams
  let jwk = {
    kty: "EC",
    crv: "P-384",
    alg: "ES384",
    x: base64urlOf(unhex(A26_UX)),
    y: base64urlOf(unhex(A26_UY)),
  }
  let publicKey = await crypto.subtle.importKey("jwk", jwk, algorithm, true, ["verify"])
  let sha384 = { name: "ECDSA", hash: "SHA-384" } as unknown as EcdsaParams
  let signature = unhex(A26_SAMPLE_SHA384_RS)
  expect(await crypto.subtle.verify(sha384, publicKey, signature, utf8("sample"))).toBe(true)
  let privateKey = await crypto.subtle.importKey(
    "jwk",
    { ...jwk, d: base64urlOf(unhex(A26_X)) },
    algorithm,
    true,
    ["sign"],
  )
  let ours = await crypto.subtle.sign(sha384, privateKey, utf8("sample"))
  expect(await crypto.subtle.verify(sha384, publicKey, ours, utf8("sample"))).toBe(true)
  await expectDom(
    () => crypto.subtle.importKey("jwk", { ...jwk, alg: "ES256" }, algorithm, true, ["verify"]),
    "DataError",
  )
  await expectDom(
    () => crypto.subtle.importKey("jwk", jwk, ECDSA_KEY, true, ["verify"]),
    "DataError",
  )
  let p521 = { name: "ECDSA", namedCurve: "P-521" } as unknown as EcKeyImportParams
  await expectDom(() => crypto.subtle.importKey("jwk", jwk, p521, true, []), "NotSupportedError")
})

// -- Detached and resizable buffers --

test("a detached buffer holds no bytes", async () => {
  let empty = await crypto.subtle.digest("SHA-256", new Uint8Array(0))
  expect(hex(await crypto.subtle.digest("SHA-256", detachedView()))).toBe(hex(empty))
  let { privateKey, publicKey } = await generatePair(false)
  let signature = await crypto.subtle.sign(ECDSA_SHA256, privateKey, detachedView())
  expect(await crypto.subtle.verify(ECDSA_SHA256, publicKey, signature, new Uint8Array(0))).toBe(
    true,
  )
  await expectDom(
    () => crypto.subtle.importKey("raw", detachedView(), ECDSA_KEY, true, []),
    "DataError",
  )
  let view = detachedView()
  expect(crypto.getRandomValues(view)).toBe(view)
})

// A native that asks "is this a buffer" of an object, or reads a detached
// one, leaves no exception pending: the next dynamic import of a module not
// loaded yet would reject with it. Every test has an engine of its own, and
// this file imports neither module, so each import loads it.
test("a subtle call leaves the next dynamic import alone", async () => {
  await crypto.subtle.digest("SHA-256", new Uint8Array(1))
  let path = await import("flux:path")
  expect(typeof path.join).toBe("function")
  await crypto.subtle.generateKey({ name: "ECDSA", namedCurve: "P-256" }, true, ["sign"])
  let fs = await import("flux:fs")
  expect(typeof fs.file).toBe("function")
})

test("getRandomValues of a detached view leaves the next dynamic import alone", async () => {
  crypto.getRandomValues(detachedView())
  let path = await import("flux:path")
  expect(typeof path.join).toBe("function")
})

test("a resizable buffer, and a view of one, is no BufferSource", async () => {
  let ResizableBuffer = ArrayBuffer as unknown as new (
    length: number,
    options: { maxByteLength: number },
  ) => ArrayBuffer
  let buffer = new ResizableBuffer(8, { maxByteLength: 16 })
  let view = new Uint8Array(buffer)
  let { privateKey } = await generatePair(false)
  for (let data of [buffer, view, new DataView(buffer)]) {
    await expectTypeError(() => crypto.subtle.digest("SHA-256", data))
    await expectTypeError(() => crypto.subtle.sign(ECDSA_SHA256, privateKey, data))
    await expectTypeError(() => crypto.subtle.importKey("raw", data, ECDSA_KEY, true, []))
  }
  expect(() => crypto.getRandomValues(view)).toThrow(TypeError)
})

// -- Bounds and conversions --

test("key_ops with a duplicate or more than 64 entries is a DataError", async () => {
  let { publicKey } = await generatePair(true)
  let jwk = await crypto.subtle.exportKey("jwk", publicKey)
  await expectDom(
    () =>
      crypto.subtle.importKey("jwk", { ...jwk, key_ops: ["verify", "verify"] }, ECDSA_KEY, true, [
        "verify",
      ]),
    "DataError",
  )
  let many = Array.from({ length: 64 }, (_, i) => `op${i}`)
  await expectDom(
    () =>
      crypto.subtle.importKey("jwk", { ...jwk, key_ops: [...many, "verify"] }, ECDSA_KEY, true, [
        "verify",
      ]),
    "DataError",
  )
  many[0] = "verify"
  await crypto.subtle.importKey("jwk", { ...jwk, key_ops: many }, ECDSA_KEY, true, ["verify"])
})

test("every JsonWebKey member converts, RSA's included", async () => {
  let { publicKey } = await generatePair(true)
  let jwk = await crypto.subtle.exportKey("jwk", publicKey)
  let withSymbol = { ...jwk, e: Symbol("e") } as unknown as JsonWebKey
  await expectTypeError(() => crypto.subtle.importKey("jwk", withSymbol, ECDSA_KEY, true, []))
  let withOth = { ...jwk, oth: [{ r: Symbol("r") }] } as unknown as JsonWebKey
  await expectTypeError(() => crypto.subtle.importKey("jwk", withOth, ECDSA_KEY, true, []))
  // Members no EC key reads convert and are then ignored.
  let rsa = { ...jwk, n: "AQAB", e: "AQAB", oth: [{ d: "a", r: "b", t: "c" }] } as JsonWebKey
  await crypto.subtle.importKey("jwk", rsa, ECDSA_KEY, true, [])
})

test("an spki or pkcs8 with a trailing byte is a DataError", async () => {
  let { privateKey, publicKey } = await generatePair(true)
  let spki = new Uint8Array(await crypto.subtle.exportKey("spki", publicKey))
  let pkcs8 = new Uint8Array(await crypto.subtle.exportKey("pkcs8", privateKey))
  await expectDom(
    () => crypto.subtle.importKey("spki", new Uint8Array([...spki, 0]), ECDSA_KEY, true, []),
    "DataError",
  )
  await expectDom(
    () =>
      crypto.subtle.importKey("pkcs8", new Uint8Array([...pkcs8, 0]), ECDSA_KEY, true, ["sign"]),
    "DataError",
  )
})

test("HMAC lengths follow the standard's steps", async () => {
  let hmac = (length?: number) => ({ name: "HMAC", hash: "SHA-256", length }) as HmacImportParams
  let seven = await crypto.subtle.generateKey(hmac(7), true, ["sign"])
  let bytes = new Uint8Array(await crypto.subtle.exportKey("raw", seven))
  expect(bytes.length).toBe(1)
  expect((bytes[0] ?? 1) & 1).toBe(0)
  let two = new Uint8Array([0xff, 0xff])
  for (let length of [17, 8]) {
    await expectDom(
      () => crypto.subtle.importKey("raw", two, hmac(length), true, ["sign"]),
      "DataError",
    )
  }
  for (let length of [9, 16]) {
    let key = await crypto.subtle.importKey("raw", two, hmac(length), true, ["sign"])
    expect((key.algorithm as HmacKeyAlgorithm).length).toBe(length)
  }
  // Import Key step 1 (a zero length) comes before step 3 (the usages).
  await expectDom(
    () => crypto.subtle.importKey("raw", two, hmac(0), true, ["encrypt"]),
    "DataError",
  )
})

test("a SharedArrayBuffer is no BufferSource; as importKey's key data it is an empty JsonWebKey", async () => {
  let shared = new SharedArrayBuffer(4)
  await expectTypeError(() => crypto.subtle.digest("SHA-256", shared as unknown as ArrayBuffer))
  await expectTypeError(() =>
    crypto.subtle.digest("SHA-256", new Uint8Array(shared) as unknown as Uint8Array),
  )
  let data = shared as unknown as JsonWebKey
  await expectDom(() => crypto.subtle.importKey("jwk", data, ECDSA_KEY, true, []), "DataError")
  await expectTypeError(() =>
    crypto.subtle.importKey("raw", shared as unknown as ArrayBuffer, ECDSA_KEY, true, []),
  )
  await expectTypeError(() =>
    crypto.subtle.importKey(
      "raw",
      new Uint8Array(shared) as unknown as Uint8Array,
      ECDSA_KEY,
      true,
      [],
    ),
  )
})
