//! A `CryptoKey`'s state: its usages, and its material, which holds the
//! key's type, its algorithm and whether it is extractable. For a private
//! or secret key, "extractable" is whether the material keeps the key's
//! bytes at all: a key that may not be exported holds only ring's key, so
//! nothing can read the bytes back.

use super::{ec, hmac, CryptoError, Hash};
use crate::value::Value;

/// A key usage (the `KeyUsage` enum).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyUsage {
  Encrypt,
  Decrypt,
  Sign,
  Verify,
  DeriveKey,
  DeriveBits,
  WrapKey,
  UnwrapKey,
}

impl KeyUsage {
  /// Every usage, in the enum's order: the order a key's usages are
  /// listed in.
  pub const ALL: [KeyUsage; 8] = [
    KeyUsage::Encrypt,
    KeyUsage::Decrypt,
    KeyUsage::Sign,
    KeyUsage::Verify,
    KeyUsage::DeriveKey,
    KeyUsage::DeriveBits,
    KeyUsage::WrapKey,
    KeyUsage::UnwrapKey,
  ];

  /// The enum value.
  pub fn name(self) -> &'static str {
    match self {
      KeyUsage::Encrypt => "encrypt",
      KeyUsage::Decrypt => "decrypt",
      KeyUsage::Sign => "sign",
      KeyUsage::Verify => "verify",
      KeyUsage::DeriveKey => "deriveKey",
      KeyUsage::DeriveBits => "deriveBits",
      KeyUsage::WrapKey => "wrapKey",
      KeyUsage::UnwrapKey => "unwrapKey",
    }
  }

  /// The usage whose enum value is `name` (case-sensitive, as an enum is).
  pub fn parse(name: &str) -> Option<Self> {
    Self::ALL.into_iter().find(|usage| usage.name() == name)
  }

  fn bit(self) -> u8 {
    1 << (self as u8)
  }
}

/// A set of usages, listed in the enum's order with no duplicates (the
/// standard's "normalized value" of a usage list).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KeyUsages(u8);

impl KeyUsages {
  /// The set of `names`; a name that is no `KeyUsage` is `Type`.
  pub fn parse(names: &[String]) -> Result<Self, CryptoError> {
    let mut set = KeyUsages::default();
    for name in names {
      let usage = KeyUsage::parse(name).ok_or_else(|| CryptoError::Type(format!("\"{name}\" is not a key usage")))?;
      set.0 |= usage.bit();
    }
    Ok(set)
  }

  /// The set of `usages`.
  pub fn of(usages: &[KeyUsage]) -> Self {
    KeyUsages(usages.iter().fold(0, |bits, usage| bits | usage.bit()))
  }

  /// The usages, in the enum's order.
  pub fn iter(&self) -> impl Iterator<Item = KeyUsage> + '_ {
    KeyUsage::ALL.into_iter().filter(|usage| self.contains(*usage))
  }

  pub fn contains(&self, usage: KeyUsage) -> bool {
    self.0 & usage.bit() != 0
  }

  pub fn is_empty(&self) -> bool {
    self.0 == 0
  }

  /// The usages both sets hold (the standard's "usage intersection").
  pub(super) fn intersection(self, other: KeyUsages) -> KeyUsages {
    KeyUsages(self.0 & other.0)
  }

  /// `Syntax` unless every usage is one of `allowed`.
  pub(super) fn check_within(self, allowed: KeyUsages) -> Result<(), CryptoError> {
    match self.iter().find(|usage| !allowed.contains(*usage)) {
      Some(usage) => Err(CryptoError::Syntax(format!("the key cannot have the usage \"{}\"", usage.name()))),
      None => Ok(()),
    }
  }
}

/// A key format (the `KeyFormat` enum).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyFormat {
  Raw,
  Spki,
  Pkcs8,
  Jwk,
}

impl KeyFormat {
  /// Every format, in the enum's order.
  pub const ALL: [KeyFormat; 4] = [KeyFormat::Raw, KeyFormat::Spki, KeyFormat::Pkcs8, KeyFormat::Jwk];

  /// The enum value.
  pub fn name(self) -> &'static str {
    match self {
      KeyFormat::Raw => "raw",
      KeyFormat::Spki => "spki",
      KeyFormat::Pkcs8 => "pkcs8",
      KeyFormat::Jwk => "jwk",
    }
  }

  /// The format whose enum value is `name`; anything else is `Type`.
  pub fn parse(name: &str) -> Result<Self, CryptoError> {
    Self::ALL
      .into_iter()
      .find(|format| format.name() == name)
      .ok_or_else(|| CryptoError::Type(format!("\"{name}\" is not a key format")))
  }
}

/// A key's type (the `KeyType` enum).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyType {
  Public,
  Private,
  Secret,
}

impl KeyType {
  /// The enum value.
  pub fn name(self) -> &'static str {
    match self {
      KeyType::Public => "public",
      KeyType::Private => "private",
      KeyType::Secret => "secret",
    }
  }
}

/// A named curve this implementation has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NamedCurve {
  P256,
  P384,
}

impl NamedCurve {
  /// Every curve this implementation has.
  pub const ALL: [NamedCurve; 2] = [NamedCurve::P256, NamedCurve::P384];

  /// The curve's name (`namedCurve`, a JWK's `crv`).
  pub fn name(self) -> &'static str {
    match self {
      NamedCurve::P256 => "P-256",
      NamedCurve::P384 => "P-384",
    }
  }

  /// The curve named `name` (case-sensitive, as `namedCurve` is).
  pub fn parse(name: &str) -> Option<Self> {
    Self::ALL.into_iter().find(|curve| curve.name() == name)
  }
}

/// A key's algorithm (the `[[algorithm]]` slot): an `EcKeyAlgorithm` or an
/// `HmacKeyAlgorithm`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyAlgorithm {
  Ecdsa { curve: NamedCurve },
  Hmac { hash: Hash, length: u32 },
}

impl KeyAlgorithm {
  /// The algorithm's name.
  pub fn name(&self) -> &'static str {
    match self {
      KeyAlgorithm::Ecdsa { .. } => super::ECDSA,
      KeyAlgorithm::Hmac { .. } => super::HMAC,
    }
  }
}

impl From<KeyAlgorithm> for Value {
  fn from(algorithm: KeyAlgorithm) -> Value {
    match algorithm {
      KeyAlgorithm::Ecdsa { curve } => {
        Value::map([("name", Value::from(algorithm.name())), ("namedCurve", curve.name().into())])
      }
      KeyAlgorithm::Hmac { hash, length } => Value::map([
        ("name", Value::from(algorithm.name())),
        ("hash", Value::map([("name", hash.name())])),
        ("length", Value::Int(i64::from(length))),
      ]),
    }
  }
}

/// The key material, by kind.
pub(super) enum Material {
  EcPrivate(ec::PrivateKey),
  EcPublic(ec::PublicKey),
  Hmac(hmac::SecretKey),
}

/// A key (a `CryptoKey`'s `[[handle]]` with its type, algorithm,
/// extractable flag and usages). Opaque: its bytes leave only through
/// `export_key`, and only when it is extractable. The material is boxed:
/// its kinds differ in size, and a key moves as a handle.
pub struct Key {
  usages: KeyUsages,
  material: Box<Material>,
}

impl Key {
  pub(super) fn new(material: Material, usages: KeyUsages) -> Self {
    Key { usages, material: Box::new(material) }
  }

  pub(super) fn material(&self) -> &Material {
    &self.material
  }

  /// The key's type.
  pub fn key_type(&self) -> KeyType {
    match &*self.material {
      Material::EcPrivate(_) => KeyType::Private,
      Material::EcPublic(_) => KeyType::Public,
      Material::Hmac(_) => KeyType::Secret,
    }
  }

  /// Whether the key may be exported.
  pub fn extractable(&self) -> bool {
    match &*self.material {
      Material::EcPrivate(key) => key.extractable(),
      Material::EcPublic(key) => key.extractable(),
      Material::Hmac(key) => key.extractable(),
    }
  }

  /// The key's algorithm.
  pub fn algorithm(&self) -> KeyAlgorithm {
    match &*self.material {
      Material::EcPrivate(key) => KeyAlgorithm::Ecdsa { curve: key.curve() },
      Material::EcPublic(key) => KeyAlgorithm::Ecdsa { curve: key.curve() },
      Material::Hmac(key) => key.algorithm(),
    }
  }

  /// The key's usages.
  pub fn usages(&self) -> &KeyUsages {
    &self.usages
  }

  /// The private scalar or the secret bytes, through the same gate the
  /// exports read them by: `None` for a key that holds none to export (a
  /// non-extractable private or secret key, a public key).
  #[cfg(test)]
  pub(crate) fn secret_material(&self) -> Option<zeroize::Zeroizing<Vec<u8>>> {
    match &*self.material {
      Material::EcPrivate(key) => key.exportable_scalar().and_then(Result::ok),
      Material::EcPublic(_) => None,
      Material::Hmac(key) => key.exportable_bytes().map(|bytes| zeroize::Zeroizing::new(bytes.to_vec())),
    }
  }
}

/// The key's description without its material.
impl std::fmt::Debug for Key {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.debug_struct("Key")
      .field("type", &self.key_type())
      .field("algorithm", &self.algorithm())
      .field("extractable", &self.extractable())
      .field("usages", &self.usages)
      .finish()
  }
}
