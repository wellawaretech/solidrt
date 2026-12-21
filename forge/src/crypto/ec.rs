//! ECDSA on P-256 and P-384 (Web Crypto section 23) over AWS-LC (aws-lc-rs):
//! key generation, signing and verifying with SHA-256, SHA-384 or SHA-512,
//! and the key formats raw (a SEC1 point), spki (RFC 5480), pkcs8 (RFC 5958
//! around RFC 5915's ECPrivateKey) and jwk (RFC 7518 section 6.2).
//!
//! The outer DER of spki and pkcs8 is checked here with RustCrypto's spki
//! and pkcs8 crates, exactly (no trailing bytes, id-ecPublicKey, a named
//! curve equal to the requested one, a BIT STRING without unused bits);
//! AWS-LC reads the key inside. Inside an ECPrivateKey, AWS-LC is as
//! lenient as Chrome's BoringSSL: a private key with leading zero bytes
//! dropped, and `[0]` parameters as an explicit curve equal to the named
//! one, are accepted.
//!
//! A point may come compressed or uncompressed; a key keeps and exports it
//! uncompressed. Every private key held is built by AWS-LC's `generate` or
//! from its scalar and its uncompressed point, so what an import carried
//! (a missing public key, a compressed one) never reaches an export.

use aws_lc_rs::encoding::{AsBigEndian, AsDer};
use aws_lc_rs::signature::{
  EcdsaCurve, EcdsaKeyPair, EcdsaSignatureFormat, EcdsaSigningAlgorithm, EcdsaVerificationAlgorithm, KeyPair,
  ParsedPublicKey, UnparsedPublicKey,
};
use der::asn1::{BitStringRef, ObjectIdentifier, OctetStringRef};
use der::{Decode, Encode};
use pkcs8::PrivateKeyInfoRef;
use spki::{AlgorithmIdentifierRef, SubjectPublicKeyInfo, SubjectPublicKeyInfoRef};
use zeroize::Zeroizing;

use super::jwk::{self, Jwk};
use super::key::{Key, Material};
use super::{CryptoError, Exported, Hash, KeyData, KeyFormat, KeyUsage, KeyUsages, NamedCurve};

/// SEC1's tags of a point (section 2.3.3): uncompressed, and compressed
/// with an even or an odd y.
const UNCOMPRESSED_TAG: u8 = 0x04;
const COMPRESSED_EVEN_TAG: u8 = 0x02;
const COMPRESSED_ODD_TAG: u8 = 0x03;

/// RFC 5480's id-ecPublicKey, the algorithm of an EC key in spki and pkcs8.
const ID_EC_PUBLIC_KEY: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.2.1");
/// RFC 5480's named curves: the two this has, and P-521, which a key may
/// claim.
const SECP256R1: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.3.1.7");
const SECP384R1: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.3.132.0.34");
const SECP521R1: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.3.132.0.35");

/// A JWK's `kty` for an EC key (RFC 7518 section 6.1).
const KTY_EC: &str = "EC";
/// The JWK `alg` of ECDSA on P-521 (RFC 7518 section 3.1): another curve
/// than the two this has.
const ALG_ES512: &str = "ES512";

/// The usages each key of a pair may have.
const PRIVATE_USAGES: [KeyUsage; 1] = [KeyUsage::Sign];
const PUBLIC_USAGES: [KeyUsage; 1] = [KeyUsage::Verify];
const PAIR_USAGES: [KeyUsage; 2] = [KeyUsage::Sign, KeyUsage::Verify];

/// What a curve is in each format.
struct CurveFacts {
  /// Its OID in spki and pkcs8.
  oid: ObjectIdentifier,
  /// The length of a private scalar and of one coordinate, in bytes.
  scalar_len: usize,
  /// The JWK `alg` of ECDSA on it (RFC 7518 section 3.1).
  jwk_alg: &'static str,
  /// The curve as AWS-LC names it.
  ecdsa: EcdsaCurve,
}

/// The facts of P-256 (secp256r1) and P-384 (secp384r1).
const P256_SCALAR_LEN: usize = 32;
const P384_SCALAR_LEN: usize = 48;
const P256_FACTS: CurveFacts =
  CurveFacts { oid: SECP256R1, scalar_len: P256_SCALAR_LEN, jwk_alg: "ES256", ecdsa: EcdsaCurve::P256 };
const P384_FACTS: CurveFacts =
  CurveFacts { oid: SECP384R1, scalar_len: P384_SCALAR_LEN, jwk_alg: "ES384", ecdsa: EcdsaCurve::P384 };

fn facts_of(curve: NamedCurve) -> &'static CurveFacts {
  match curve {
    NamedCurve::P256 => &P256_FACTS,
    NamedCurve::P384 => &P384_FACTS,
  }
}

impl CurveFacts {
  /// An uncompressed point: the tag and two coordinates.
  fn point_len(&self) -> usize {
    1 + 2 * self.scalar_len
  }

  /// A compressed point: the tag and x.
  fn compressed_len(&self) -> usize {
    1 + self.scalar_len
  }

  /// A signature: r and s, one scalar each (IEEE P1363).
  fn signature_len(&self) -> usize {
    2 * self.scalar_len
  }
}

/// The curve `name` names; any other than P-256 and P-384 (P-521
/// included) is `NotSupported`.
fn curve(name: &str) -> Result<NamedCurve, CryptoError> {
  NamedCurve::parse(name)
    .ok_or_else(|| CryptoError::NotSupported(format!("the curve \"{name}\" is not supported (P-256 and P-384 are)")))
}

/// AWS-LC's signing algorithm of ECDSA on `curve` with `hash`, r and s as
/// fixed-length bytes; SHA-1 is `NotSupported`.
fn signing_alg(curve: NamedCurve, hash: Hash) -> Result<&'static EcdsaSigningAlgorithm, CryptoError> {
  EcdsaSigningAlgorithm::get(facts_of(curve).ecdsa, hash.digest_algorithm(), EcdsaSignatureFormat::Fixed)
    .ok_or_else(|| CryptoError::NotSupported(format!("ECDSA with {} is not supported", hash.name())))
}

/// The algorithm a key pair of `curve` is built with; a signature picks
/// its own hash (`Held::sign`).
fn key_alg(curve: NamedCurve) -> Result<&'static EcdsaSigningAlgorithm, CryptoError> {
  signing_alg(curve, Hash::Sha256)
}

/// A private key's AWS-LC key pair. Only an exportable one reaches its
/// private scalar: a sealed one signs and nothing else.
enum Held {
  Exportable(EcdsaKeyPair),
  Sealed(EcdsaKeyPair),
}

impl Held {
  fn new(pair: EcdsaKeyPair, extractable: bool) -> Self {
    if extractable {
      Held::Exportable(pair)
    } else {
      Held::Sealed(pair)
    }
  }

  /// A signature of `data` with `alg` (the key's curve, any hash).
  fn sign(&self, alg: &'static EcdsaSigningAlgorithm, data: &[u8]) -> Result<Vec<u8>, CryptoError> {
    let (Held::Exportable(pair) | Held::Sealed(pair)) = self;
    let signer = pair.with_algorithm(alg).map_err(|_| CryptoError::Operation("the key's curve is another".into()))?;
    let signature = signer
      .sign(&crate::random::system_random(), data)
      .map_err(|_| CryptoError::Operation("the signature could not be made".into()))?;
    Ok(signature.as_ref().to_vec())
  }

  /// The pair, when it may be exported.
  fn exportable(&self) -> Option<&EcdsaKeyPair> {
    match self {
      Held::Exportable(pair) => Some(pair),
      Held::Sealed(_) => None,
    }
  }
}

/// A private key: its curve, AWS-LC's key pair and its uncompressed point.
pub(super) struct PrivateKey {
  curve: NamedCurve,
  held: Held,
  public: Box<[u8]>,
}

impl PrivateKey {
  /// The key of scalar `d` and uncompressed point `q`; AWS-LC checks that
  /// `d` is in range and that `q` is its point (`Data` when not).
  fn new(curve: NamedCurve, d: &[u8], q: &[u8], extractable: bool) -> Result<Self, CryptoError> {
    let pair = EcdsaKeyPair::from_private_key_and_public_key(key_alg(curve)?, d, q)
      .map_err(|_| CryptoError::Data("the private key does not match its public key".into()))?;
    Ok(Self::of(curve, pair, extractable))
  }

  /// The key of `pair`, built by AWS-LC's `generate` or from a scalar and
  /// its uncompressed point.
  fn of(curve: NamedCurve, pair: EcdsaKeyPair, extractable: bool) -> Self {
    let public = pair.public_key().as_ref().into();
    PrivateKey { curve, held: Held::new(pair, extractable), public }
  }

  pub(super) fn curve(&self) -> NamedCurve {
    self.curve
  }

  pub(super) fn extractable(&self) -> bool {
    self.held.exportable().is_some()
  }

  /// The private scalar, the one way to it: `None` for a key that may not
  /// be exported.
  pub(super) fn exportable_scalar(&self) -> Option<Result<Zeroizing<Vec<u8>>, CryptoError>> {
    let pair = self.held.exportable()?;
    Some(scalar_of(pair))
  }
}

/// The scalar of `pair`, its curve's length in bytes.
fn scalar_of(pair: &EcdsaKeyPair) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
  let bin = AsBigEndian::as_be_bytes(&pair.private_key()).map_err(|_| encode_failed())?;
  Ok(Zeroizing::new(bin.as_ref().to_vec()))
}

/// A public key: its curve and its uncompressed point.
pub(super) struct PublicKey {
  curve: NamedCurve,
  point: Box<[u8]>,
  extractable: bool,
}

impl PublicKey {
  pub(super) fn curve(&self) -> NamedCurve {
    self.curve
  }

  pub(super) fn extractable(&self) -> bool {
    self.extractable
  }
}

fn public_key(curve: NamedCurve, point: Box<[u8]>, extractable: bool, usages: KeyUsages) -> Key {
  Key::new(Material::EcPublic(PublicKey { curve, point, extractable }), usages)
}

fn private_key(key: PrivateKey, usages: KeyUsages) -> Key {
  Key::new(Material::EcPrivate(key), usages)
}

/// Generate a key pair (23.7.3): the public key extractable with the
/// usages' "verify", the private key with their "sign".
pub(super) fn generate(curve_name: &str, extractable: bool, usages: KeyUsages) -> Result<(Key, Key), CryptoError> {
  usages.check_within(KeyUsages::of(&PAIR_USAGES))?;
  let curve = curve(curve_name)?;
  let pair = EcdsaKeyPair::generate(key_alg(curve)?)
    .map_err(|_| CryptoError::Operation("the key pair could not be generated".into()))?;
  let private = PrivateKey::of(curve, pair, extractable);
  let public = public_key(curve, private.public.clone(), true, usages.intersection(KeyUsages::of(&PUBLIC_USAGES)));
  Ok((public, private_key(private, usages.intersection(KeyUsages::of(&PRIVATE_USAGES)))))
}

/// Import a key (23.7.4). The requested curve is checked first.
pub(super) fn import(
  format: KeyFormat,
  data: KeyData<'_>,
  curve_name: &str,
  extractable: bool,
  usages: KeyUsages,
) -> Result<Key, CryptoError> {
  let curve = curve(curve_name)?;
  match (format, data) {
    (KeyFormat::Spki, KeyData::Bytes(bytes)) => {
      usages.check_within(KeyUsages::of(&PUBLIC_USAGES))?;
      Ok(public_key(curve, parse_spki(curve, bytes)?, extractable, usages))
    }
    (KeyFormat::Pkcs8, KeyData::Bytes(bytes)) => {
      usages.check_within(KeyUsages::of(&PRIVATE_USAGES))?;
      Ok(private_key(parse_pkcs8(curve, bytes, extractable)?, usages))
    }
    (KeyFormat::Raw, KeyData::Bytes(bytes)) => {
      usages.check_within(KeyUsages::of(&PUBLIC_USAGES))?;
      Ok(public_key(curve, public_point(curve, bytes)?, extractable, usages))
    }
    (KeyFormat::Jwk, KeyData::Jwk(jwk)) => import_jwk(curve, jwk, extractable, usages),
    (format, _) => Err(CryptoError::Type(format!("the key data does not fit the format \"{}\"", format.name()))),
  }
}

/// Import a JWK (23.7.4, format "jwk"): a private key when it has `d`.
fn import_jwk(curve: NamedCurve, jwk: &Jwk, extractable: bool, usages: KeyUsages) -> Result<Key, CryptoError> {
  let private = jwk.d.is_some();
  usages.check_within(KeyUsages::of(if private { &PRIVATE_USAGES } else { &PUBLIC_USAGES }))?;
  if jwk.kty.as_deref() != Some(KTY_EC) {
    return Err(CryptoError::Data(format!("the JWK's \"kty\" is not \"{KTY_EC}\"")));
  }
  jwk::check_use_ops_ext(jwk, usages, extractable)?;
  let crv = curve.name();
  if jwk.crv.as_deref() != Some(crv) {
    return Err(CryptoError::Data(format!("the JWK's \"crv\" is not \"{crv}\"")));
  }
  let facts = facts_of(curve);
  if let Some(alg) = jwk.alg.as_deref() {
    if alg != facts.jwk_alg {
      let ecdsa = alg == ALG_ES512 || NamedCurve::ALL.iter().any(|other| facts_of(*other).jwk_alg == alg);
      let why = if ecdsa { format!("is for another curve than {crv}") } else { "is not an ECDSA algorithm".into() };
      return Err(CryptoError::Data(format!("the JWK's \"alg\" \"{alg}\" {why}")));
    }
  }
  let x = jwk::decode_exact("x", jwk.x.as_deref(), facts.scalar_len)?;
  let y = jwk::decode_exact("y", jwk.y.as_deref(), facts.scalar_len)?;
  let mut point = Vec::with_capacity(facts.point_len());
  point.push(UNCOMPRESSED_TAG);
  point.extend_from_slice(&x);
  point.extend_from_slice(&y);
  let point = public_point(curve, &point)?;
  if !private {
    return Ok(public_key(curve, point, extractable, usages));
  }
  let d = jwk::decode_exact("d", jwk.d.as_ref().map(|d| d.as_str()), facts.scalar_len)?;
  Ok(private_key(PrivateKey::new(curve, &d, &point, extractable)?, usages))
}

/// Export `key` (23.7.5). The caller checked that it is extractable.
pub(super) fn export(format: KeyFormat, key: &Key) -> Result<Exported, CryptoError> {
  match (format, key.material()) {
    (KeyFormat::Raw, Material::EcPublic(public)) => Ok(Exported::Bytes(Zeroizing::new(public.point.to_vec()))),
    (KeyFormat::Spki, Material::EcPublic(public)) => Ok(Exported::Bytes(spki_der(public.curve, &public.point)?)),
    (KeyFormat::Pkcs8, Material::EcPrivate(private)) => Ok(Exported::Bytes(pkcs8_der(private)?)),
    (KeyFormat::Jwk, Material::EcPublic(public)) => Ok(Exported::Jwk(jwk_of(public.curve, &public.point, None, key))),
    (KeyFormat::Jwk, Material::EcPrivate(private)) => {
      let scalar = private.exportable_scalar().ok_or_else(not_extractable)??;
      Ok(Exported::Jwk(jwk_of(private.curve, &private.public, Some(&scalar), key)))
    }
    (KeyFormat::Raw | KeyFormat::Spki, Material::EcPrivate(_)) => {
      Err(CryptoError::InvalidAccess(format!("a private key does not export as \"{}\"", format.name())))
    }
    (KeyFormat::Pkcs8, Material::EcPublic(_)) => {
      Err(CryptoError::InvalidAccess("a public key does not export as \"pkcs8\"".into()))
    }
    (_, Material::Hmac(_)) => Err(CryptoError::InvalidAccess("the key is not an ECDSA key".into())),
  }
}

fn not_extractable() -> CryptoError {
  CryptoError::InvalidAccess("the key is not extractable".into())
}

/// The JWK of uncompressed point `q` (and of scalar `d`).
fn jwk_of(curve: NamedCurve, q: &[u8], d: Option<&[u8]>, key: &Key) -> Jwk {
  let (x, y) = q[1..].split_at(facts_of(curve).scalar_len);
  Jwk {
    crv: Some(curve.name().into()),
    d: d.map(jwk::encode_secret),
    ext: Some(key.extractable()),
    key_ops: Some(jwk::key_ops(key.usages())),
    kty: Some(KTY_EC.into()),
    x: Some(jwk::encode(x)),
    y: Some(jwk::encode(y)),
    ..Jwk::default()
  }
}

/// Sign (23.7.1): a private key, a hash of SHA-2, r and s.
pub(super) fn sign(hash: Hash, key: &Key, data: &[u8]) -> Result<Vec<u8>, CryptoError> {
  let Material::EcPrivate(private) = key.material() else {
    return Err(CryptoError::InvalidAccess("an ECDSA signature needs a private key".into()));
  };
  private.held.sign(signing_alg(private.curve, hash)?, data)
}

/// Verify (23.7.2): a public key; a signature of another length than the
/// curve's r and s is `false`.
pub(super) fn verify(hash: Hash, key: &Key, signature: &[u8], data: &[u8]) -> Result<bool, CryptoError> {
  let Material::EcPublic(public) = key.material() else {
    return Err(CryptoError::InvalidAccess("an ECDSA verification needs a public key".into()));
  };
  let alg = signing_alg(public.curve, hash)?;
  if signature.len() != facts_of(public.curve).signature_len() {
    return Ok(false);
  }
  let key = UnparsedPublicKey::new(alg.verification_algorithm(), &public.point);
  Ok(key.verify(data, signature).is_ok())
}

// ----- Points and DER -----

/// The uncompressed form of SEC1 point `bytes` on `curve` (section 2.3.4:
/// uncompressed or compressed; the identity, a hybrid form and any other
/// shape are `Data`), checked on the curve by AWS-LC.
fn public_point(curve: NamedCurve, bytes: &[u8]) -> Result<Box<[u8]>, CryptoError> {
  let facts = facts_of(curve);
  let shape = match bytes.first() {
    Some(&UNCOMPRESSED_TAG) => bytes.len() == facts.point_len(),
    Some(&COMPRESSED_EVEN_TAG | &COMPRESSED_ODD_TAG) => bytes.len() == facts.compressed_len(),
    _ => false,
  };
  let not_a_point = || CryptoError::Data(format!("the public key is not a point on {}", curve.name()));
  if !shape {
    return Err(not_a_point());
  }
  let alg: &'static EcdsaVerificationAlgorithm = key_alg(curve)?.verification_algorithm();
  let parsed = ParsedPublicKey::new(alg, bytes).map_err(|_| not_a_point())?;
  // AWS-LC's SubjectPublicKeyInfo of the key carries the point
  // uncompressed, whatever form it was read in.
  let der = parsed.as_der().map_err(|_| encode_failed())?;
  let spki = SubjectPublicKeyInfoRef::from_der(der.as_ref()).map_err(|_| encode_failed())?;
  let point = spki.subject_public_key.as_bytes().ok_or_else(encode_failed)?;
  if point.len() != facts.point_len() || point.first() != Some(&UNCOMPRESSED_TAG) {
    return Err(encode_failed());
  }
  Ok(point.into())
}

/// `Data` unless the algorithm identifier is id-ecPublicKey with `curve`
/// as its named curve.
fn check_algorithm(algorithm: &AlgorithmIdentifierRef<'_>, curve: NamedCurve) -> Result<(), CryptoError> {
  if algorithm.oid != ID_EC_PUBLIC_KEY {
    return Err(CryptoError::Data("the key's algorithm is not id-ecPublicKey".into()));
  }
  let parameters =
    algorithm.parameters.ok_or_else(|| CryptoError::Data("the key's algorithm has no parameters".into()))?;
  let named = ObjectIdentifier::try_from(parameters)
    .map_err(|_| CryptoError::Data("the key's parameters are not a named curve".into()))?;
  if named == facts_of(curve).oid {
    return Ok(());
  }
  let name = match named {
    SECP256R1 => NamedCurve::P256.name(),
    SECP384R1 => NamedCurve::P384.name(),
    SECP521R1 => "P-521",
    _ => "an unknown curve",
  };
  Err(CryptoError::Data(format!("the key is on {name}, not {}", curve.name())))
}

/// A DER failure as `Data`, naming what did not parse.
fn data_error(what: &'static str) -> impl Fn(der::Error) -> CryptoError {
  move |_| CryptoError::Data(format!("the {what} is not valid DER"))
}

/// The uncompressed point of a SubjectPublicKeyInfo on `curve`.
fn parse_spki(curve: NamedCurve, bytes: &[u8]) -> Result<Box<[u8]>, CryptoError> {
  let spki = SubjectPublicKeyInfoRef::from_der(bytes).map_err(data_error("SubjectPublicKeyInfo"))?;
  check_algorithm(&spki.algorithm, curve)?;
  let point = spki
    .subject_public_key
    .as_bytes()
    .ok_or_else(|| CryptoError::Data("the key's BIT STRING has unused bits".into()))?;
  public_point(curve, point)
}

/// The private key of a PrivateKeyInfo on `curve`, rebuilt from its scalar
/// and uncompressed point. AWS-LC computes the point of an ECPrivateKey
/// without one, and checks one that is there.
fn parse_pkcs8(curve: NamedCurve, bytes: &[u8], extractable: bool) -> Result<PrivateKey, CryptoError> {
  let info = PrivateKeyInfoRef::from_der(bytes).map_err(data_error("PrivateKeyInfo"))?;
  check_algorithm(&info.algorithm, curve)?;
  let read = EcdsaKeyPair::from_pkcs8(key_alg(curve)?, bytes)
    .map_err(|_| CryptoError::Data("the PrivateKeyInfo holds no valid private key".into()))?;
  let scalar = scalar_of(&read)?;
  PrivateKey::new(curve, &scalar, read.public_key().as_ref(), extractable)
}

/// The DER of a SubjectPublicKeyInfo of uncompressed point `q` (91 bytes
/// on P-256, 120 on P-384).
fn spki_der(curve: NamedCurve, q: &[u8]) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
  let spki = SubjectPublicKeyInfo {
    algorithm: spki::AlgorithmIdentifier { oid: ID_EC_PUBLIC_KEY, parameters: Some(facts_of(curve).oid) },
    subject_public_key: BitStringRef::from_bytes(q).map_err(|_| encode_failed())?,
  };
  spki.to_der().map(Zeroizing::new).map_err(|_| encode_failed())
}

/// The DER of a PrivateKeyInfo of `key` in the standard's form (23.7.5):
/// AWS-LC's ECPrivateKey, which holds the curve and the public key (150
/// bytes on P-256, 194 on P-384).
fn pkcs8_der(key: &PrivateKey) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
  let pair = key.held.exportable().ok_or_else(not_extractable)?;
  let ec = AsDer::as_der(&pair.private_key()).map_err(|_| encode_failed())?;
  let info = pkcs8::PrivateKeyInfo::<ObjectIdentifier, &OctetStringRef, BitStringRef<'_>> {
    algorithm: spki::AlgorithmIdentifier { oid: ID_EC_PUBLIC_KEY, parameters: Some(facts_of(key.curve).oid) },
    private_key: OctetStringRef::new(ec.as_ref()).map_err(|_| encode_failed())?,
    public_key: None,
  };
  info.to_der().map(Zeroizing::new).map_err(|_| encode_failed())
}

/// An encoding failure: not expected for these fixed-size structures.
fn encode_failed() -> CryptoError {
  CryptoError::Operation("the key could not be encoded".into())
}
