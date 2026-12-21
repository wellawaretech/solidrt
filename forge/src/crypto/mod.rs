//! Engine-free Web Crypto core.
//!
//! The scripting-engine-independent half of the W3C Web Cryptography API
//! (`crypto.getRandomValues`, `crypto.randomUUID` and `crypto.subtle`): the
//! table of the algorithms each operation knows and the members of their
//! parameters (section 18, "normalize an algorithm"), the key material and
//! its rules, and the operations themselves: the SHA digests, ECDSA on
//! P-256 and P-384 with SHA-256, SHA-384 or SHA-512, and HMAC, all on
//! AWS-LC (aws-lc-rs). It names no scripting-engine types; the
//! marshalling layer (`flux/src/standards_plugins/crypto.rs` with its JS
//! source `crypto.js`) converts the arguments as Web IDL says, normalizes an
//! algorithm over `lookup`, and turns a `CryptoError` into the exception the
//! standard names.
//!
//! The random bytes (`crate::random`), the key generation and the ECDSA
//! nonces all come from AWS-LC's generator, which the OS seeds and no host
//! seeds.

mod ec;
mod hmac;
mod jwk;
mod key;

pub use jwk::{Jwk, MAX_JWK_KEY_OPS};
pub use key::{Key, KeyAlgorithm, KeyFormat, KeyType, KeyUsage, KeyUsages, NamedCurve};
pub use zeroize::Zeroizing;

use crate::value::Value;

/// A failed operation, by the exception the standard names for it. The
/// string is the message, without the API's name: the marshalling layer
/// prefixes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CryptoError {
  /// A `TypeError`: a required member is missing, a value is of the wrong
  /// type.
  Type(String),
  /// "NotSupportedError": the algorithm, the curve or the format is not
  /// one this implementation has.
  NotSupported(String),
  /// "SyntaxError": a usage the key cannot have, or no usage at all.
  Syntax(String),
  /// "DataError": key data that does not parse or does not agree with
  /// itself or with the request.
  Data(String),
  /// "InvalidAccessError": the key does not allow the operation.
  InvalidAccess(String),
  /// "OperationError": the operation failed for a reason of its own.
  Operation(String),
  /// "TypeMismatchError": `getRandomValues` on an array that is not one of
  /// the integer typed arrays.
  TypeMismatch(String),
  /// "QuotaExceededError": `getRandomValues` on more than
  /// `MAX_RANDOM_BYTES`.
  QuotaExceeded(String),
}

impl CryptoError {
  /// The name of the `DOMException` this error is ("NotSupportedError",
  /// ...), `None` for `Type`, which is a `TypeError`.
  pub fn dom_exception_name(&self) -> Option<&'static str> {
    match self {
      CryptoError::Type(_) => None,
      CryptoError::NotSupported(_) => Some("NotSupportedError"),
      CryptoError::Syntax(_) => Some("SyntaxError"),
      CryptoError::Data(_) => Some("DataError"),
      CryptoError::InvalidAccess(_) => Some("InvalidAccessError"),
      CryptoError::Operation(_) => Some("OperationError"),
      CryptoError::TypeMismatch(_) => Some("TypeMismatchError"),
      CryptoError::QuotaExceeded(_) => Some("QuotaExceededError"),
    }
  }

  /// The message.
  pub fn message(&self) -> &str {
    match self {
      CryptoError::Type(message)
      | CryptoError::NotSupported(message)
      | CryptoError::Syntax(message)
      | CryptoError::Data(message)
      | CryptoError::InvalidAccess(message)
      | CryptoError::Operation(message)
      | CryptoError::TypeMismatch(message)
      | CryptoError::QuotaExceeded(message) => message,
    }
  }
}

impl std::fmt::Display for CryptoError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str(self.message())
  }
}

impl std::error::Error for CryptoError {}

/// Web Crypto 10.1.1 step 3: the most bytes one `getRandomValues` call
/// fills. Also the bound of a generated HMAC key (`MAX_RANDOM_BYTES * 8`
/// bits), which keeps a huge requested length from allocating.
pub const MAX_RANDOM_BYTES: usize = 65_536;

/// Fill `bytes` from the OS random source (`getRandomValues`). More than
/// `MAX_RANDOM_BYTES` is `QuotaExceeded`; a failed source is `Operation`.
pub fn fill_random(bytes: &mut [u8]) -> Result<(), CryptoError> {
  if bytes.len() > MAX_RANDOM_BYTES {
    return Err(CryptoError::QuotaExceeded(format!(
      "the array is {} bytes, more than the {MAX_RANDOM_BYTES} one call fills",
      bytes.len()
    )));
  }
  crate::random::fill(bytes).map_err(|error| CryptoError::Operation(error.to_string()))
}

/// The bytes of a UUID.
const UUID_BYTES: usize = 16;

/// A random version 4 UUID (RFC 9562), hyphenated, in lowercase hex
/// (`randomUUID`).
pub fn random_uuid() -> Result<String, CryptoError> {
  let mut bytes = [0u8; UUID_BYTES];
  crate::random::fill(&mut bytes).map_err(|error| CryptoError::Operation(error.to_string()))?;
  Ok(uuid::Builder::from_random_bytes(bytes).into_uuid().hyphenated().to_string())
}

/// The operations of `SubtleCrypto` that normalize an algorithm, as the
/// standard names them (`exportKey` takes none).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
  Digest,
  GenerateKey,
  ImportKey,
  Sign,
  Verify,
  Encrypt,
  Decrypt,
  DeriveBits,
  DeriveKey,
  WrapKey,
  UnwrapKey,
}

impl Operation {
  const ALL: [Operation; 11] = [
    Operation::Digest,
    Operation::GenerateKey,
    Operation::ImportKey,
    Operation::Sign,
    Operation::Verify,
    Operation::Encrypt,
    Operation::Decrypt,
    Operation::DeriveBits,
    Operation::DeriveKey,
    Operation::WrapKey,
    Operation::UnwrapKey,
  ];

  /// The operation the `SubtleCrypto` method `name` normalizes for.
  pub fn parse(name: &str) -> Option<Self> {
    Self::ALL.into_iter().find(|op| op.method() == name)
  }

  /// The `SubtleCrypto` method's name.
  pub fn method(self) -> &'static str {
    match self {
      Operation::Digest => "digest",
      Operation::GenerateKey => "generateKey",
      Operation::ImportKey => "importKey",
      Operation::Sign => "sign",
      Operation::Verify => "verify",
      Operation::Encrypt => "encrypt",
      Operation::Decrypt => "decrypt",
      Operation::DeriveBits => "deriveBits",
      Operation::DeriveKey => "deriveKey",
      Operation::WrapKey => "wrapKey",
      Operation::UnwrapKey => "unwrapKey",
    }
  }
}

/// The Web IDL type of a member of an algorithm's parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberType {
  /// `DOMString` (a `NamedCurve`).
  DomString,
  /// `HashAlgorithmIdentifier`, normalized as a digest.
  HashAlgorithm,
  /// `[EnforceRange] unsigned long`.
  UnsignedLong,
}

impl MemberType {
  /// The type's Web IDL name.
  pub fn idl_name(self) -> &'static str {
    match self {
      MemberType::DomString => "DOMString",
      MemberType::HashAlgorithm => "HashAlgorithmIdentifier",
      MemberType::UnsignedLong => "unsigned long",
    }
  }
}

/// One member of an algorithm's parameters dictionary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Member {
  pub key: &'static str,
  pub kind: MemberType,
  pub required: bool,
}

/// An algorithm an operation knows: its canonical name and the members of
/// its parameters dictionary beyond `name`, in lexicographic order (the
/// order Web IDL reads a dictionary in).
#[derive(Debug, PartialEq, Eq)]
pub struct Registration {
  pub name: &'static str,
  pub members: &'static [Member],
}

impl From<&Registration> for Value {
  fn from(registration: &Registration) -> Value {
    let members = registration
      .members
      .iter()
      .map(|member| Value::list([Value::from(member.key), member.kind.idl_name().into(), member.required.into()]));
    Value::map([("name", Value::from(registration.name)), ("members", Value::List(members.collect()))])
  }
}

const NO_MEMBERS: &[Member] = &[];
/// EcKeyGenParams and EcKeyImportParams.
const EC_KEY_MEMBERS: &[Member] = &[Member { key: "namedCurve", kind: MemberType::DomString, required: true }];
/// HmacKeyGenParams and HmacImportParams.
const HMAC_KEY_MEMBERS: &[Member] = &[
  Member { key: "hash", kind: MemberType::HashAlgorithm, required: true },
  Member { key: "length", kind: MemberType::UnsignedLong, required: false },
];
/// EcdsaParams.
const ECDSA_MEMBERS: &[Member] = &[Member { key: "hash", kind: MemberType::HashAlgorithm, required: true }];

const ECDSA: &str = "ECDSA";
const HMAC: &str = "HMAC";

const DIGESTS: &[Registration] = &[
  Registration { name: "SHA-1", members: NO_MEMBERS },
  Registration { name: "SHA-256", members: NO_MEMBERS },
  Registration { name: "SHA-384", members: NO_MEMBERS },
  Registration { name: "SHA-512", members: NO_MEMBERS },
];
const KEY_ALGORITHMS: &[Registration] =
  &[Registration { name: ECDSA, members: EC_KEY_MEMBERS }, Registration { name: HMAC, members: HMAC_KEY_MEMBERS }];
const SIGNATURES: &[Registration] =
  &[Registration { name: ECDSA, members: ECDSA_MEMBERS }, Registration { name: HMAC, members: NO_MEMBERS }];

/// The algorithms `op` knows.
fn registrations(op: Operation) -> &'static [Registration] {
  match op {
    Operation::Digest => DIGESTS,
    Operation::GenerateKey | Operation::ImportKey => KEY_ALGORITHMS,
    Operation::Sign | Operation::Verify => SIGNATURES,
    Operation::Encrypt
    | Operation::Decrypt
    | Operation::DeriveBits
    | Operation::DeriveKey
    | Operation::WrapKey
    | Operation::UnwrapKey => &[],
  }
}

/// The algorithm `name` of `op`, matched ASCII case-insensitively as the
/// standard says; an algorithm `op` does not know is `NotSupported`.
pub fn lookup(op: Operation, name: &str) -> Result<&'static Registration, CryptoError> {
  registrations(op)
    .iter()
    .find(|registration| registration.name.eq_ignore_ascii_case(name))
    .ok_or_else(|| CryptoError::NotSupported(format!("the algorithm \"{name}\" is not supported for {}", op.method())))
}

/// A SHA hash function.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hash {
  Sha1,
  Sha256,
  Sha384,
  Sha512,
}

/// The block sizes of the hash functions, in bits (FIPS 180-4): the
/// default length of an HMAC key.
const SHA1_SHA256_BLOCK_BITS: u32 = 512;
const SHA384_SHA512_BLOCK_BITS: u32 = 1024;

impl Hash {
  /// The canonical name.
  pub fn name(self) -> &'static str {
    match self {
      Hash::Sha1 => "SHA-1",
      Hash::Sha256 => "SHA-256",
      Hash::Sha384 => "SHA-384",
      Hash::Sha512 => "SHA-512",
    }
  }

  /// The hash of canonical name `name`.
  pub fn parse(name: &str) -> Option<Self> {
    [Hash::Sha1, Hash::Sha256, Hash::Sha384, Hash::Sha512].into_iter().find(|hash| hash.name() == name)
  }

  /// The hash `name` names, matched as a digest algorithm (`lookup`).
  fn normalize(name: &str) -> Result<Self, CryptoError> {
    let registration = lookup(Operation::Digest, name)?;
    Hash::parse(registration.name)
      .ok_or_else(|| CryptoError::NotSupported(format!("the hash \"{name}\" is not supported")))
  }

  /// The block size in bits.
  pub fn block_bits(self) -> u32 {
    match self {
      Hash::Sha1 | Hash::Sha256 => SHA1_SHA256_BLOCK_BITS,
      Hash::Sha384 | Hash::Sha512 => SHA384_SHA512_BLOCK_BITS,
    }
  }

  fn digest_algorithm(self) -> &'static aws_lc_rs::digest::Algorithm {
    match self {
      Hash::Sha1 => &aws_lc_rs::digest::SHA1_FOR_LEGACY_USE_ONLY,
      Hash::Sha256 => &aws_lc_rs::digest::SHA256,
      Hash::Sha384 => &aws_lc_rs::digest::SHA384,
      Hash::Sha512 => &aws_lc_rs::digest::SHA512,
    }
  }

  /// The digest of `data`: forge's one SHA implementation (the WebSocket
  /// accept check uses SHA-1 through it).
  pub(crate) fn digest(self, data: &[u8]) -> Vec<u8> {
    aws_lc_rs::digest::digest(self.digest_algorithm(), data).as_ref().to_vec()
  }

  fn hmac_algorithm(self) -> aws_lc_rs::hmac::Algorithm {
    match self {
      Hash::Sha1 => aws_lc_rs::hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY,
      Hash::Sha256 => aws_lc_rs::hmac::HMAC_SHA256,
      Hash::Sha384 => aws_lc_rs::hmac::HMAC_SHA384,
      Hash::Sha512 => aws_lc_rs::hmac::HMAC_SHA512,
    }
  }
}

/// A normalized algorithm: the canonical name and the members the
/// marshalling layer converted (`hash` the canonical name of a normalized
/// digest). A member the algorithm does not take is ignored.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AlgorithmParams {
  pub name: String,
  pub named_curve: Option<String>,
  pub hash: Option<String>,
  pub length: Option<u32>,
}

impl AlgorithmParams {
  /// Parameters with `name` and no members.
  pub fn named(name: &str) -> Self {
    AlgorithmParams { name: name.to_string(), ..AlgorithmParams::default() }
  }

  /// The named curve, required.
  fn curve(&self) -> Result<&str, CryptoError> {
    self.named_curve.as_deref().ok_or_else(|| CryptoError::Type("the algorithm's namedCurve is required".into()))
  }

  /// The hash, required.
  fn hash(&self) -> Result<Hash, CryptoError> {
    let name = self.hash.as_deref().ok_or_else(|| CryptoError::Type("the algorithm's hash is required".into()))?;
    Hash::normalize(name)
  }
}

/// Hash `data` with the digest `params` names (`digest`).
pub fn digest(params: &AlgorithmParams, data: &[u8]) -> Result<Vec<u8>, CryptoError> {
  Ok(Hash::normalize(&params.name)?.digest(data))
}

/// What `generate_key` made: a secret key, or a key pair.
#[derive(Debug)]
pub enum Generated {
  Key(Key),
  Pair { public: Key, private: Key },
}

/// Key data to import: bytes (raw, spki, pkcs8) or a JSON Web Key.
#[derive(Debug)]
pub enum KeyData<'a> {
  Bytes(&'a [u8]),
  Jwk(&'a Jwk),
}

/// An exported key: bytes (raw, spki, pkcs8) or a JSON Web Key. The bytes
/// are wiped when dropped (a private or secret key's are its key); the
/// caller copies them out.
#[derive(Debug, PartialEq, Eq)]
pub enum Exported {
  Bytes(Zeroizing<Vec<u8>>),
  Jwk(Jwk),
}

/// A private or secret key with no usage cannot be used for anything: the
/// standard's SyntaxError (14.3.6, 14.3.9).
fn check_usable(key: &Key) -> Result<(), CryptoError> {
  if key.key_type() != KeyType::Public && key.usages().is_empty() {
    return Err(CryptoError::Syntax(format!("a {} key needs at least one usage", key.key_type().name())));
  }
  Ok(())
}

/// Generate a key of the algorithm `params` names (`generateKey`).
pub fn generate_key(params: &AlgorithmParams, extractable: bool, usages: KeyUsages) -> Result<Generated, CryptoError> {
  let registration = lookup(Operation::GenerateKey, &params.name)?;
  let generated = match registration.name {
    ECDSA => {
      let (public, private) = ec::generate(params.curve()?, extractable, usages)?;
      Generated::Pair { public, private }
    }
    _ => Generated::Key(hmac::generate(params.hash()?, params.length, extractable, usages)?),
  };
  match &generated {
    Generated::Key(key) | Generated::Pair { private: key, .. } => check_usable(key)?,
  }
  Ok(generated)
}

/// Import a key of the algorithm `params` names from `data` in `format`
/// (`importKey`).
pub fn import_key(
  format: KeyFormat,
  data: KeyData<'_>,
  params: &AlgorithmParams,
  extractable: bool,
  usages: KeyUsages,
) -> Result<Key, CryptoError> {
  let registration = lookup(Operation::ImportKey, &params.name)?;
  let key = match registration.name {
    ECDSA => ec::import(format, data, params.curve()?, extractable, usages)?,
    _ => hmac::import(format, data, params.hash()?, params.length, extractable, usages)?,
  };
  check_usable(&key)?;
  Ok(key)
}

/// Export `key` in `format` (`exportKey`). A key that is not extractable
/// is `InvalidAccess`, checked first.
pub fn export_key(format: KeyFormat, key: &Key) -> Result<Exported, CryptoError> {
  if !key.extractable() {
    return Err(CryptoError::InvalidAccess("the key is not extractable".into()));
  }
  match key.material() {
    key::Material::EcPrivate(_) | key::Material::EcPublic(_) => ec::export(format, key),
    key::Material::Hmac(_) => hmac::export(format, key),
  }
}

/// The checks every signature operation starts with (14.3.3, 14.3.4): the
/// key is of the algorithm the parameters name and has the usage.
fn check_key_for(
  params: &AlgorithmParams,
  op: Operation,
  key: &Key,
  usage: KeyUsage,
) -> Result<&'static str, CryptoError> {
  let registration = lookup(op, &params.name)?;
  if key.algorithm().name() != registration.name {
    return Err(CryptoError::InvalidAccess(format!(
      "the key is an {} key, not an {} key",
      key.algorithm().name(),
      registration.name
    )));
  }
  if !key.usages().contains(usage) {
    return Err(CryptoError::InvalidAccess(format!("the key's usages do not include \"{}\"", usage.name())));
  }
  Ok(registration.name)
}

/// Sign `data` with `key` (`sign`): an ECDSA signature is r and s, each as
/// long as the curve's order (IEEE P1363), an HMAC the tag.
pub fn sign(params: &AlgorithmParams, key: &Key, data: &[u8]) -> Result<Vec<u8>, CryptoError> {
  match check_key_for(params, Operation::Sign, key, KeyUsage::Sign)? {
    ECDSA => ec::sign(params.hash()?, key, data),
    _ => hmac::sign(key, data),
  }
}

/// Verify `signature` over `data` with `key` (`verify`). A signature of the
/// wrong length is `false`, not an error.
pub fn verify(params: &AlgorithmParams, key: &Key, signature: &[u8], data: &[u8]) -> Result<bool, CryptoError> {
  match check_key_for(params, Operation::Verify, key, KeyUsage::Verify)? {
    ECDSA => ec::verify(params.hash()?, key, signature, data),
    _ => hmac::verify(key, signature, data),
  }
}
