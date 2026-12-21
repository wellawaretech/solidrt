//! HMAC (Web Crypto section 31) over AWS-LC (aws-lc-rs): a secret key of any length in
//! bits with one of the SHA hashes, in the formats raw and jwk (RFC 7518
//! section 6.4, `kty` "oct"). A key whose length is not a whole number of
//! bytes keeps its first `length` bits; the bits after them are cleared.

use zeroize::Zeroizing;

use super::jwk::{self, Jwk};
use super::key::{Key, KeyAlgorithm, Material};
use super::{CryptoError, Exported, Hash, KeyData, KeyFormat, KeyUsage, KeyUsages, MAX_RANDOM_BYTES};

/// Bits in a byte: a key's length is in bits, its material in bytes.
const BITS_PER_BYTE: u32 = 8;

/// The usages an HMAC key may have.
const HMAC_USAGES: [KeyUsage; 2] = [KeyUsage::Sign, KeyUsage::Verify];

/// A JWK's `kty` for a symmetric key (RFC 7518 section 6.4).
const KTY_OCT: &str = "oct";

/// A secret key: AWS-LC's key, its hash and length, and its bytes, kept
/// only when the key may be exported.
pub(super) struct SecretKey {
  key: aws_lc_rs::hmac::Key,
  hash: Hash,
  length: u32,
  bytes: Option<Zeroizing<Vec<u8>>>,
}

impl SecretKey {
  pub(super) fn extractable(&self) -> bool {
    self.bytes.is_some()
  }

  pub(super) fn algorithm(&self) -> KeyAlgorithm {
    KeyAlgorithm::Hmac { hash: self.hash, length: self.length }
  }

  /// The key bytes, the one way to them: `None` for a key that may not be
  /// exported (it holds none).
  pub(super) fn exportable_bytes(&self) -> Option<&[u8]> {
    self.bytes.as_deref().map(Vec::as_slice)
  }
}

/// The JWK `alg` of HMAC with `hash` (RFC 7518 section 3.2, and Web
/// Crypto's "HS1" for SHA-1).
fn jwk_alg(hash: Hash) -> &'static str {
  match hash {
    Hash::Sha1 => "HS1",
    Hash::Sha256 => "HS256",
    Hash::Sha384 => "HS384",
    Hash::Sha512 => "HS512",
  }
}

/// Clear the bits of `bytes` past the first `length`.
fn clear_trailing_bits(bytes: &mut [u8], length: u32) {
  let used = length % BITS_PER_BYTE;
  if used != 0 {
    if let Some(last) = bytes.last_mut() {
      *last &= u8::MAX << (BITS_PER_BYTE - used);
    }
  }
}

fn secret_key(hash: Hash, length: u32, bytes: Zeroizing<Vec<u8>>, extractable: bool, usages: KeyUsages) -> Key {
  let key = aws_lc_rs::hmac::Key::new(hash.hmac_algorithm(), &bytes);
  Key::new(Material::Hmac(SecretKey { key, hash, length, bytes: extractable.then_some(bytes) }), usages)
}

/// Generate a key (31.6.3): `length` bits, the hash's block size when
/// absent. A length of 0, or above `MAX_RANDOM_BYTES * 8` bits (a bound of
/// this implementation), is `Operation`.
pub(super) fn generate(
  hash: Hash,
  length: Option<u32>,
  extractable: bool,
  usages: KeyUsages,
) -> Result<Key, CryptoError> {
  usages.check_within(KeyUsages::of(&HMAC_USAGES))?;
  let length = match length {
    None => hash.block_bits(),
    Some(0) => return Err(CryptoError::Operation("an HMAC key cannot be 0 bits long".into())),
    Some(length) => length,
  };
  let byte_len = length.div_ceil(BITS_PER_BYTE) as usize;
  if byte_len > MAX_RANDOM_BYTES {
    return Err(CryptoError::Operation(format!(
      "an HMAC key of {length} bits is longer than the {} bits this generates",
      MAX_RANDOM_BYTES as u64 * u64::from(BITS_PER_BYTE)
    )));
  }
  let mut bytes = Zeroizing::new(vec![0u8; byte_len]);
  crate::random::fill(&mut bytes).map_err(|error| CryptoError::Operation(error.to_string()))?;
  clear_trailing_bits(&mut bytes, length);
  Ok(secret_key(hash, length, bytes, extractable, usages))
}

/// Import a key (31.6.4).
pub(super) fn import(
  format: KeyFormat,
  data: KeyData<'_>,
  hash: Hash,
  length: Option<u32>,
  extractable: bool,
  usages: KeyUsages,
) -> Result<Key, CryptoError> {
  // The editor's draft checks a zero length first (Import Key, step 1),
  // before the usages (step 3): "If the length member of
  // normalizedAlgorithm is present and is zero, then throw a DataError."
  if length == Some(0) {
    return Err(CryptoError::Data("an HMAC key cannot be 0 bits long".into()));
  }
  usages.check_within(KeyUsages::of(&HMAC_USAGES))?;
  let mut bytes = match (format, data) {
    (KeyFormat::Raw, KeyData::Bytes(bytes)) => Zeroizing::new(bytes.to_vec()),
    (KeyFormat::Jwk, KeyData::Jwk(jwk)) => import_jwk(jwk, hash, extractable, usages)?,
    (KeyFormat::Spki | KeyFormat::Pkcs8, KeyData::Bytes(_)) => {
      return Err(CryptoError::NotSupported(format!("an HMAC key does not import as \"{}\"", format.name())));
    }
    (format, _) => {
      return Err(CryptoError::Type(format!("the key data does not fit the format \"{}\"", format.name())));
    }
  };
  let data_bits = u64::try_from(bytes.len()).unwrap_or(u64::MAX).saturating_mul(u64::from(BITS_PER_BYTE));
  if data_bits == 0 {
    return Err(CryptoError::Data("an HMAC key cannot be empty".into()));
  }
  let length = match length {
    None => {
      u32::try_from(data_bits).map_err(|_| CryptoError::Data(format!("an HMAC key of {data_bits} bits is too long")))?
    }
    Some(length) if u64::from(length) > data_bits => {
      return Err(CryptoError::Data(format!("the length {length} is more than the key's {data_bits} bits")));
    }
    Some(length) if u64::from(length) + u64::from(BITS_PER_BYTE) <= data_bits => {
      return Err(CryptoError::Data(format!(
        "the length {length} leaves a whole byte of the key's {data_bits} bits unused"
      )));
    }
    Some(length) => length,
  };
  clear_trailing_bits(&mut bytes, length);
  Ok(secret_key(hash, length, bytes, extractable, usages))
}

/// The key bytes of a JWK (31.6.4, format "jwk").
fn import_jwk(jwk: &Jwk, hash: Hash, extractable: bool, usages: KeyUsages) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
  if jwk.kty.as_deref() != Some(KTY_OCT) {
    return Err(CryptoError::Data(format!("the JWK's \"kty\" is not \"{KTY_OCT}\"")));
  }
  let bytes = jwk::decode("k", jwk.k.as_ref().map(|k| k.as_str()))?;
  let expected = jwk_alg(hash);
  if let Some(alg) = &jwk.alg {
    if alg != expected {
      return Err(CryptoError::Data(format!("the JWK's \"alg\" is \"{alg}\", not \"{expected}\"")));
    }
  }
  jwk::check_use_ops_ext(jwk, usages, extractable)?;
  Ok(bytes)
}

/// The secret key of `key`.
fn secret(key: &Key) -> Result<&SecretKey, CryptoError> {
  match key.material() {
    Material::Hmac(secret) => Ok(secret),
    _ => Err(CryptoError::InvalidAccess("the key is not an HMAC key".into())),
  }
}

/// Export `key` (31.6.5). The caller checked that it is extractable.
pub(super) fn export(format: KeyFormat, key: &Key) -> Result<Exported, CryptoError> {
  let secret = secret(key)?;
  let bytes =
    secret.exportable_bytes().ok_or_else(|| CryptoError::InvalidAccess("the key is not extractable".into()))?;
  match format {
    KeyFormat::Raw => Ok(Exported::Bytes(Zeroizing::new(bytes.to_vec()))),
    KeyFormat::Jwk => Ok(Exported::Jwk(Jwk {
      alg: Some(jwk_alg(secret.hash).into()),
      ext: Some(key.extractable()),
      k: Some(jwk::encode_secret(bytes)),
      key_ops: Some(jwk::key_ops(key.usages())),
      kty: Some(KTY_OCT.into()),
      ..Jwk::default()
    })),
    KeyFormat::Spki | KeyFormat::Pkcs8 => {
      Err(CryptoError::NotSupported(format!("an HMAC key does not export as \"{}\"", format.name())))
    }
  }
}

/// The tag of `data` (31.6.1).
pub(super) fn sign(key: &Key, data: &[u8]) -> Result<Vec<u8>, CryptoError> {
  Ok(aws_lc_rs::hmac::sign(&secret(key)?.key, data).as_ref().to_vec())
}

/// Whether `signature` is the tag of `data`, compared in constant time
/// (31.6.2).
pub(super) fn verify(key: &Key, signature: &[u8], data: &[u8]) -> Result<bool, CryptoError> {
  Ok(aws_lc_rs::hmac::verify(&secret(key)?.key, data, signature).is_ok())
}
