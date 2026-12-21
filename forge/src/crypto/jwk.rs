//! The JSON Web Key format (RFC 7517, the members RFC 7518 section 6 defines
//! for EC and symmetric keys) as Web Crypto's `JsonWebKey` dictionary: the
//! members an import reads, the members an export writes, base64url without
//! padding, and the checks every algorithm's JWK import shares (`use`,
//! `key_ops`, `ext`).

use base64::Engine;
use zeroize::Zeroizing;

use super::{CryptoError, KeyUsages};

/// RFC 7518 section 2: a JWK's byte values are base64url without padding.
/// Strict: padding and bits past the last byte are refused.
const BASE64URL: base64::engine::GeneralPurpose = base64::engine::general_purpose::URL_SAFE_NO_PAD;

/// The `use` a signing key may declare (RFC 7517 section 4.2).
const USE_SIGNATURE: &str = "sig";

/// The most entries a JWK's `key_ops` may list. The standard's operations
/// are eight; RFC 7517 lets a key list others, and the list comes from
/// outside, so it is bounded: a longer one is a `DataError`.
pub const MAX_JWK_KEY_OPS: usize = 64;

/// A JSON Web Key: the `JsonWebKey` members of the key types this
/// implementation has (EC and oct). `key_use` is the member `use`. The
/// private members (`d`, `k`) are wiped when dropped.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Jwk {
  pub alg: Option<String>,
  pub crv: Option<String>,
  pub d: Option<Zeroizing<String>>,
  pub ext: Option<bool>,
  pub k: Option<Zeroizing<String>>,
  pub key_ops: Option<Vec<String>>,
  pub kty: Option<String>,
  pub key_use: Option<String>,
  pub x: Option<String>,
  pub y: Option<String>,
}

/// The members, the private ones (`d`, `k`) shown as present or absent
/// only.
impl std::fmt::Debug for Jwk {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    let hidden = |value: &Option<Zeroizing<String>>| value.as_ref().map(|_| "<private>");
    f.debug_struct("Jwk")
      .field("alg", &self.alg)
      .field("crv", &self.crv)
      .field("d", &hidden(&self.d))
      .field("ext", &self.ext)
      .field("k", &hidden(&self.k))
      .field("key_ops", &self.key_ops)
      .field("kty", &self.kty)
      .field("use", &self.key_use)
      .field("x", &self.x)
      .field("y", &self.y)
      .finish()
  }
}

/// `bytes` as base64url without padding.
pub(super) fn encode(bytes: &[u8]) -> String {
  BASE64URL.encode(bytes)
}

/// Private or secret `bytes` as base64url without padding, wiped when
/// dropped.
pub(super) fn encode_secret(bytes: &[u8]) -> Zeroizing<String> {
  let mut text = Zeroizing::new(String::new());
  BASE64URL.encode_string(bytes, &mut text);
  text
}

/// The bytes of the member `name`, `value`; absent or not strict base64url
/// is `Data`.
pub(super) fn decode(name: &str, value: Option<&str>) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
  let value = value.ok_or_else(|| CryptoError::Data(format!("the JWK has no \"{name}\"")))?;
  BASE64URL
    .decode(value)
    .map(Zeroizing::new)
    .map_err(|_| CryptoError::Data(format!("the JWK's \"{name}\" is not base64url without padding")))
}

/// The bytes of the member `name`, which must be exactly `len` bytes long.
pub(super) fn decode_exact(name: &str, value: Option<&str>, len: usize) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
  let bytes = decode(name, value)?;
  if bytes.len() != len {
    return Err(CryptoError::Data(format!("the JWK's \"{name}\" is {} bytes, not {len}", bytes.len())));
  }
  Ok(bytes)
}

/// The checks every JWK import makes after its `kty` (Web Crypto's import
/// steps of ECDSA and HMAC): a `use` other than "sig" when usages are
/// asked for, a `key_ops` longer than `MAX_JWK_KEY_OPS`, with a duplicate
/// (RFC 7517 section 4.3) or without one of the usages, and `ext: false`
/// for an extractable import are `Data`.
pub(super) fn check_use_ops_ext(jwk: &Jwk, usages: KeyUsages, extractable: bool) -> Result<(), CryptoError> {
  if let Some(key_use) = &jwk.key_use {
    if !usages.is_empty() && key_use != USE_SIGNATURE {
      return Err(CryptoError::Data(format!("the JWK's \"use\" is \"{key_use}\", not \"{USE_SIGNATURE}\"")));
    }
  }
  if let Some(ops) = &jwk.key_ops {
    if ops.len() > MAX_JWK_KEY_OPS {
      return Err(CryptoError::Data(format!(
        "the JWK's \"key_ops\" lists {} entries, more than {MAX_JWK_KEY_OPS}",
        ops.len()
      )));
    }
    let mut seen = std::collections::HashSet::with_capacity(ops.len());
    for op in ops {
      if !seen.insert(op.as_str()) {
        return Err(CryptoError::Data(format!("the JWK's \"key_ops\" lists \"{op}\" twice")));
      }
    }
    if let Some(missing) = usages.iter().find(|usage| !ops.iter().any(|op| op == usage.name())) {
      return Err(CryptoError::Data(format!("the JWK's \"key_ops\" does not allow \"{}\"", missing.name())));
    }
  }
  if jwk.ext == Some(false) && extractable {
    return Err(CryptoError::Data("the JWK is not extractable (\"ext\" is false)".into()));
  }
  Ok(())
}

/// The `key_ops` of an exported key: its usages.
pub(super) fn key_ops(usages: &KeyUsages) -> Vec<String> {
  usages.iter().map(|usage| usage.name().to_string()).collect()
}
