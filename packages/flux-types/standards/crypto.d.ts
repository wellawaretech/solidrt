// crypto. The W3C Web Cryptography API as flux has it: `crypto` with
// `getRandomValues`, `randomUUID` and `subtle`; the digests SHA-1, SHA-256,
// SHA-384 and SHA-512; ECDSA on P-256 and P-384 with SHA-256, SHA-384 or
// SHA-512, and HMAC, with key generation, import, export, signing and
// verifying. P-384 is the stronger choice where the server allows it;
// P-256 is the most widely accepted. Every random byte (`getRandomValues`,
// `randomUUID`, key generation, ECDSA nonces) comes from a cryptographic
// generator the OS seeds (AWS-LC's); the test and render hosts never seed
// it: `sol test` and `sol render` seed `Math.random`, never these.
//
// Each `SubtleCrypto` method runs at once and returns a promise that is
// already settled; every failure, a wrong argument included, rejects it
// with a `TypeError` or a `DOMException` of the standard's name
// ("NotSupportedError", "SyntaxError", "DataError", "InvalidAccessError",
// "OperationError").
//
// A key lives as long as its `CryptoKey`. To keep a key across a restart,
// generate it extractable, export it as "jwk", store the JSON where the app
// keeps its data, and import it again with `extractable: false` and the
// usages it needs:
//
//   let pair = await crypto.subtle.generateKey(
//     { name: "ECDSA", namedCurve: "P-256" }, true, ["sign", "verify"])
//   let saved = JSON.stringify(await crypto.subtle.exportKey("jwk", pair.privateKey))
//   // ... after the restart:
//   let key = await crypto.subtle.importKey(
//     "jwk", JSON.parse(saved), { name: "ECDSA", namedCurve: "P-256" }, false, ["sign"])
//
// An EC public key imports with its point compressed or uncompressed; it
// exports uncompressed. A "pkcs8" export is in the standard's form: its
// ECPrivateKey holds the curve and the public key. An import takes it
// with or without either; inside the ECPrivateKey it also takes a private
// key with leading zero bytes dropped, and parameters given as the
// explicit form of the named curve (as Chrome does). The DER around it
// must be exact: a trailing byte, another curve or another algorithm is a
// "DataError".
//
// Left out:
// - encrypt, decrypt, deriveKey, deriveBits, wrapKey and unwrapKey: no
//   algorithm has them, so each rejects with "NotSupportedError" once its
//   arguments convert.
// - Every other algorithm (RSA, AES, ECDH, HKDF, PBKDF2, Ed25519, X25519)
//   and the curve P-521: "NotSupportedError".
// - ECDSA with SHA-1: "NotSupportedError".
// - Shared and resizable buffers (Web IDL; no method here takes
//   [AllowShared] or [AllowResizable]): where an argument is a
//   `BufferSource` (data, signature, wrapped key), a SharedArrayBuffer, a
//   resizable ArrayBuffer and a view of either are a `TypeError`, and so is
//   such a view for `getRandomValues`. `importKey`'s key data is
//   `BufferSource` or `JsonWebKey`: a resizable buffer and a view of a
//   shared or resizable one are a `TypeError`, while a SharedArrayBuffer
//   itself converts as a `JsonWebKey` with no members (a "jwk" import of it
//   rejects with "DataError", the other formats with a `TypeError`).
// - `getRandomValues` over more than 65536 bytes throws a `DOMException`
//   named "QuotaExceededError"; the newer `QuotaExceededError` class is not
//   there.
// - A `CryptoKey` does not cross to another isolate (`flux:isolate`) or
//   through `structuredClone`, and there is no IndexedDB to keep one in.
// - A generated HMAC key is at most 524288 bits (65536 bytes); a longer
//   `length` rejects with "OperationError".
// - A JWK's `key_ops` lists at most 64 entries; a longer one is a
//   "DataError".
// - The runtime wipes the key bytes it holds and the copies it makes;
//   what reaches JS (an exported key's ArrayBuffer or JWK strings) stays
//   in the engine's memory until it is collected.

/** The type of a key. */
type KeyType = "public" | "private" | "secret"

/** What a key may be used for. */
type KeyUsage =
  "encrypt" | "decrypt" | "sign" | "verify" | "deriveKey" | "deriveBits" | "wrapKey" | "unwrapKey"

/** The formats a key imports from and exports to. */
type KeyFormat = "raw" | "spki" | "pkcs8" | "jwk"

/** The digests; matched without regard to ASCII case. */
type HashAlgorithmName = "SHA-1" | "SHA-256" | "SHA-384" | "SHA-512"

/** The named curves. */
type NamedCurve = "P-256" | "P-384"

/** An algorithm by its name; matched without regard to ASCII case. */
interface Algorithm {
  name: string
}

/** An algorithm, as a name or as an object with its parameters. */
type AlgorithmIdentifier = Algorithm | string

/** A digest, as a name or as `{ name }`. */
type HashAlgorithmIdentifier = AlgorithmIdentifier

/** A key's algorithm, as `CryptoKey.algorithm` gives it. */
interface KeyAlgorithm {
  name: string
}

/** The algorithm of an ECDSA key. */
interface EcKeyAlgorithm extends KeyAlgorithm {
  name: "ECDSA"
  namedCurve: NamedCurve
}

/** The algorithm of an HMAC key: its hash and its length in bits. */
interface HmacKeyAlgorithm extends KeyAlgorithm {
  name: "HMAC"
  hash: KeyAlgorithm
  length: number
}

/** `generateKey` for ECDSA. */
interface EcKeyGenParams extends Algorithm {
  name: "ECDSA"
  namedCurve: NamedCurve
}

/** `importKey` for ECDSA. */
interface EcKeyImportParams extends Algorithm {
  name: "ECDSA"
  namedCurve: NamedCurve
}

/** The hashes ECDSA signs with. */
type EcdsaHashName = "SHA-256" | "SHA-384" | "SHA-512"

/** `sign` and `verify` with ECDSA: SHA-256, SHA-384 or SHA-512. */
interface EcdsaParams extends Algorithm {
  name: "ECDSA"
  hash: EcdsaHashName | { name: EcdsaHashName }
}

/**
 * `generateKey` for HMAC: `length` in bits, the hash's block size (512
 * for SHA-1 and SHA-256, 1024 for SHA-384 and SHA-512) when absent.
 */
interface HmacKeyGenParams extends Algorithm {
  name: "HMAC"
  hash: HashAlgorithmIdentifier
  length?: number
}

/**
 * `importKey` for HMAC: `length` in bits, within the last byte of the key
 * data; the key data's length when absent.
 */
interface HmacImportParams extends Algorithm {
  name: "HMAC"
  hash: HashAlgorithmIdentifier
  length?: number
}

/** A JSON Web Key (RFC 7517) with the members of EC and symmetric keys. */
interface JsonWebKey {
  alg?: string
  crv?: string
  d?: string
  ext?: boolean
  k?: string
  key_ops?: string[]
  kty?: string
  use?: string
  x?: string
  y?: string
}

/** The two keys `generateKey` makes for ECDSA. */
interface CryptoKeyPair {
  privateKey: CryptoKey
  publicKey: CryptoKey
}

/**
 * A key. Its material stays in the runtime: it leaves only through
 * `exportKey`, and only when the key is extractable.
 */
declare class CryptoKey {
  private constructor()
  readonly type: KeyType
  /** Whether `exportKey` may export the key. */
  readonly extractable: boolean
  /** The same object on every read; changing it changes no key. */
  readonly algorithm: KeyAlgorithm
  /** The same array on every read, in the order of `KeyUsage`, no duplicates. */
  readonly usages: KeyUsage[]
}

declare class SubtleCrypto {
  private constructor()
  /** Hash `data`. */
  digest(algorithm: HashAlgorithmIdentifier, data: BufferSource): Promise<ArrayBuffer>
  /**
   * An ECDSA key pair: the public key extractable with the usages'
   * "verify", the private key `extractable` with their "sign".
   */
  generateKey(
    algorithm: EcKeyGenParams,
    extractable: boolean,
    keyUsages: readonly KeyUsage[],
  ): Promise<CryptoKeyPair>
  /** An HMAC key. */
  generateKey(
    algorithm: HmacKeyGenParams,
    extractable: boolean,
    keyUsages: readonly KeyUsage[],
  ): Promise<CryptoKey>
  generateKey(
    algorithm: AlgorithmIdentifier,
    extractable: boolean,
    keyUsages: readonly KeyUsage[],
  ): Promise<CryptoKey | CryptoKeyPair>
  /**
   * A key from a JSON Web Key. An ECDSA key with `d` is private, else
   * public; an HMAC key has `kty` "oct".
   */
  importKey(
    format: "jwk",
    keyData: JsonWebKey,
    algorithm: AlgorithmIdentifier | EcKeyImportParams | HmacImportParams,
    extractable: boolean,
    keyUsages: readonly KeyUsage[],
  ): Promise<CryptoKey>
  /**
   * A key from bytes: "raw" (an ECDSA public point, compressed or not, or
   * HMAC key bytes), "spki" (an ECDSA public key) or "pkcs8" (an ECDSA
   * private key).
   */
  importKey(
    format: Exclude<KeyFormat, "jwk">,
    keyData: BufferSource,
    algorithm: AlgorithmIdentifier | EcKeyImportParams | HmacImportParams,
    extractable: boolean,
    keyUsages: readonly KeyUsage[],
  ): Promise<CryptoKey>
  /** An extractable key as a JSON Web Key. */
  exportKey(format: "jwk", key: CryptoKey): Promise<JsonWebKey>
  /**
   * An extractable key as bytes: "raw" (an ECDSA public key's uncompressed
   * point, or HMAC key bytes), "spki" (an ECDSA public key), "pkcs8" (an
   * ECDSA private key).
   */
  exportKey(format: Exclude<KeyFormat, "jwk">, key: CryptoKey): Promise<ArrayBuffer>
  /** An ECDSA signature (r and s, 32 bytes each on P-256, 48 on P-384) or an HMAC tag. */
  sign(
    algorithm: EcdsaParams | AlgorithmIdentifier,
    key: CryptoKey,
    data: BufferSource,
  ): Promise<ArrayBuffer>
  /** Whether `signature` is valid; a signature of the wrong length is not. */
  verify(
    algorithm: EcdsaParams | AlgorithmIdentifier,
    key: CryptoKey,
    signature: BufferSource,
    data: BufferSource,
  ): Promise<boolean>
  /** No algorithm has it: rejects with "NotSupportedError". */
  encrypt(algorithm: AlgorithmIdentifier, key: CryptoKey, data: BufferSource): Promise<never>
  /** No algorithm has it: rejects with "NotSupportedError". */
  decrypt(algorithm: AlgorithmIdentifier, key: CryptoKey, data: BufferSource): Promise<never>
  /** No algorithm has it: rejects with "NotSupportedError". */
  deriveKey(
    algorithm: AlgorithmIdentifier,
    baseKey: CryptoKey,
    derivedKeyType: AlgorithmIdentifier,
    extractable: boolean,
    keyUsages: readonly KeyUsage[],
  ): Promise<never>
  /** No algorithm has it: rejects with "NotSupportedError". */
  deriveBits(
    algorithm: AlgorithmIdentifier,
    baseKey: CryptoKey,
    length?: number | null,
  ): Promise<never>
  /** No algorithm has it: rejects with "NotSupportedError". */
  wrapKey(
    format: KeyFormat,
    key: CryptoKey,
    wrappingKey: CryptoKey,
    wrapAlgorithm: AlgorithmIdentifier,
  ): Promise<never>
  /** No algorithm has it: rejects with "NotSupportedError". */
  unwrapKey(
    format: KeyFormat,
    wrappedKey: BufferSource,
    unwrappingKey: CryptoKey,
    unwrapAlgorithm: AlgorithmIdentifier,
    unwrappedKeyAlgorithm: AlgorithmIdentifier,
    extractable: boolean,
    keyUsages: readonly KeyUsage[],
  ): Promise<never>
}

declare class Crypto {
  private constructor()
  /** The same object on every read. */
  readonly subtle: SubtleCrypto
  /**
   * Fill `array` with bytes of the OS random source and return it. Any
   * other view than the nine integer typed arrays throws a "TypeMismatchError"
   * `DOMException`, more than 65536 bytes a "QuotaExceededError" one.
   */
  getRandomValues<
    T extends
      | Int8Array
      | Uint8Array
      | Uint8ClampedArray
      | Int16Array
      | Uint16Array
      | Int32Array
      | Uint32Array
      | BigInt64Array
      | BigUint64Array,
  >(array: T): T
  /** A random version 4 UUID (RFC 9562) in lowercase hex. */
  randomUUID(): `${string}-${string}-${string}-${string}-${string}`
}

declare var crypto: Crypto
