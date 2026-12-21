//! forge::crypto against the standards' own vectors: RFC 6234 (the SHA
//! digests of "abc"), RFC 6979 A.2.5 and A.2.6 (ECDSA on P-256 and P-384),
//! RFC 7515 A.3 (a JWS signed with ES256 and its JWK), RFC 4231 and RFC
//! 2202 (HMAC), and the Web Crypto rules for usages, formats, points and
//! the extractable flag.

use crate::crypto::{
  digest, export_key, fill_random, generate_key, import_key, lookup, random_uuid, sign, verify, AlgorithmParams,
  CryptoError, Exported, Generated, Jwk, Key, KeyData, KeyFormat, KeyUsage, KeyUsages, MemberType, Operation,
  Zeroizing, MAX_JWK_KEY_OPS, MAX_RANDOM_BYTES,
};

fn hex(bytes: &[u8]) -> String {
  bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Vec<u8> {
  let text: String = text.chars().filter(|c| !c.is_whitespace()).collect();
  (0..text.len()).step_by(2).map(|at| u8::from_str_radix(&text[at..at + 2], 16).expect("a hex byte")).collect()
}

fn b64url(bytes: &[u8]) -> String {
  use base64::Engine;
  base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

fn unb64url(text: &str) -> Vec<u8> {
  use base64::Engine;
  base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(text).expect("base64url")
}

/// The DER of a TLV of `tag` around `content`, its length in the short or
/// the long form (one or two length bytes, enough for these keys).
fn tlv(tag: u8, content: &[u8]) -> Vec<u8> {
  /// DER's short length form ends below this; the long form's markers for
  /// one and two length bytes.
  const SHORT_FORM_END: usize = 0x80;
  const ONE_LENGTH_BYTE: u8 = 0x81;
  const TWO_LENGTH_BYTES: u8 = 0x82;
  let mut out = vec![tag];
  let len = content.len();
  if len < SHORT_FORM_END {
    out.push(u8::try_from(len).expect("a short length"));
  } else if let Ok(len) = u8::try_from(len) {
    out.extend([ONE_LENGTH_BYTE, len]);
  } else {
    out.push(TWO_LENGTH_BYTES);
    out.extend(u16::try_from(len).expect("a two-byte length").to_be_bytes());
  }
  out.extend_from_slice(content);
  out
}

/// DER tags.
const SEQUENCE: u8 = 0x30;
const INTEGER: u8 = 0x02;
const OCTET_STRING: u8 = 0x04;
const BIT_STRING: u8 = 0x03;
const OBJECT_ID: u8 = 0x06;
const NULL_TAG: u8 = 0x05;
const PARAMETERS_FIELD: u8 = 0xa0;
const PUBLIC_KEY_FIELD: u8 = 0xa1;

/// The OID contents of id-ecPublicKey, secp256r1 and secp384r1 (RFC 5480).
const ID_EC_PUBLIC_KEY: &str = "2a8648ce3d0201";
const SECP256R1: &str = "2a8648ce3d030107";
const SECP384R1: &str = "2b81040022";

/// A PrivateKeyInfo on the curve of OID `curve` around an ECPrivateKey of
/// scalar `d`, with optional `[0]` parameters and `[1]` public point.
fn pkcs8_of(curve: &str, d: &[u8], parameters: Option<&str>, public: Option<&[u8]>) -> Vec<u8> {
  let mut ec = tlv(INTEGER, &[1]);
  ec.extend(tlv(OCTET_STRING, d));
  if let Some(oid) = parameters {
    ec.extend(tlv(PARAMETERS_FIELD, &tlv(OBJECT_ID, &unhex(oid))));
  }
  if let Some(point) = public {
    ec.extend(tlv(PUBLIC_KEY_FIELD, &tlv(BIT_STRING, &[&[0][..], point].concat())));
  }
  let algorithm = tlv(SEQUENCE, &[tlv(OBJECT_ID, &unhex(ID_EC_PUBLIC_KEY)), tlv(OBJECT_ID, &unhex(curve))].concat());
  tlv(SEQUENCE, &[tlv(INTEGER, &[0]), algorithm, tlv(OCTET_STRING, &tlv(SEQUENCE, &ec))].concat())
}

/// A SubjectPublicKeyInfo with the algorithm parameters `parameters` (a
/// whole TLV, or none) around `point`.
fn spki_of(parameters: Option<Vec<u8>>, point: &[u8]) -> Vec<u8> {
  let mut algorithm = tlv(OBJECT_ID, &unhex(ID_EC_PUBLIC_KEY));
  if let Some(parameters) = parameters {
    algorithm.extend(parameters);
  }
  tlv(SEQUENCE, &[tlv(SEQUENCE, &algorithm), tlv(BIT_STRING, &[&[0][..], point].concat())].concat())
}

fn usages(list: &[KeyUsage]) -> KeyUsages {
  KeyUsages::of(list)
}

fn ecdsa_key_params(curve: &str) -> AlgorithmParams {
  AlgorithmParams { named_curve: Some(curve.into()), ..AlgorithmParams::named("ECDSA") }
}

fn ecdsa_params(hash: &str) -> AlgorithmParams {
  AlgorithmParams { hash: Some(hash.into()), ..AlgorithmParams::named("ECDSA") }
}

fn hmac_key_params(hash: &str, length: Option<u32>) -> AlgorithmParams {
  AlgorithmParams { hash: Some(hash.into()), length, ..AlgorithmParams::named("HMAC") }
}

fn generate_pair(curve: &str, extractable: bool) -> (Key, Key) {
  match generate_key(&ecdsa_key_params(curve), extractable, usages(&[KeyUsage::Sign, KeyUsage::Verify]))
    .expect("generate a pair")
  {
    Generated::Pair { public, private } => (public, private),
    Generated::Key(_) => panic!("ECDSA generates a pair"),
  }
}

fn exported_bytes(format: KeyFormat, key: &Key) -> Vec<u8> {
  match export_key(format, key).expect("export") {
    Exported::Bytes(bytes) => bytes.to_vec(),
    Exported::Jwk(_) => panic!("{} exports bytes", format.name()),
  }
}

fn exported_jwk(key: &Key) -> Jwk {
  match export_key(KeyFormat::Jwk, key).expect("export jwk") {
    Exported::Jwk(jwk) => jwk,
    Exported::Bytes(_) => panic!("jwk exports a JWK"),
  }
}

fn import_on(
  curve: &str,
  format: KeyFormat,
  bytes: &[u8],
  extractable: bool,
  list: &[KeyUsage],
) -> Result<Key, CryptoError> {
  import_key(format, KeyData::Bytes(bytes), &ecdsa_key_params(curve), extractable, usages(list))
}

fn import_bytes(format: KeyFormat, bytes: &[u8], extractable: bool, list: &[KeyUsage]) -> Result<Key, CryptoError> {
  import_on(P256, format, bytes, extractable, list)
}

fn import_jwk_on(curve: &str, jwk: Jwk, extractable: bool, list: &[KeyUsage]) -> Result<Key, CryptoError> {
  import_key(KeyFormat::Jwk, KeyData::Jwk(&jwk), &ecdsa_key_params(curve), extractable, usages(list))
}

fn import_jwk(jwk: Jwk, extractable: bool, list: &[KeyUsage]) -> Result<Key, CryptoError> {
  import_jwk_on(P256, jwk, extractable, list)
}

fn is_data(result: Result<Key, CryptoError>) -> bool {
  matches!(result, Err(CryptoError::Data(_)))
}

const P256: &str = "P-256";
const P384: &str = "P-384";

/// The byte lengths of a point (uncompressed), a signature and the SPKI
/// and PKCS#8 exports on each curve, and the end of x in an uncompressed
/// point (the tag, then x).
const P256_POINT_LEN: usize = 65;
const P384_POINT_LEN: usize = 97;
const P256_SIGNATURE_LEN: usize = 64;
const P384_SIGNATURE_LEN: usize = 96;
const P256_SPKI_LEN: usize = 91;
const P384_SPKI_LEN: usize = 120;
const P256_PKCS8_LEN: usize = 150;
const P384_PKCS8_LEN: usize = 194;
const P256_X_END: usize = 33;

/// The DER of an SPKI's header on each curve (id-ecPublicKey, the curve, a
/// BIT STRING of the point), before the point.
const P256_SPKI_PREFIX: &str = "3059301306072a8648ce3d020106082a8648ce3d030107034200";
const P384_SPKI_PREFIX: &str = "3076301006072a8648ce3d020106052b81040022036200";
/// The `[0]` parameters an ECPrivateKey in the standard's form holds.
const P256_PARAMETERS_FIELD: &str = "a00a06082a8648ce3d030107";
const P384_PARAMETERS_FIELD: &str = "a00706052b81040022";

// RFC 6234 section 8.5, TEST1 ("abc") for each hash.
const SHA1_ABC: &str = "A9993E364706816ABA3E25717850C26C9CD0D89D";
const SHA256_ABC: &str = "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD";
const SHA384_ABC: &str =
  "CB00753F45A35E8BB5A03D699AC65007272C32AB0EDED1631A8B605A43FF5BED8086072BA1E7CC2358BAECA134C825A7";
const SHA512_ABC: &str = "DDAF35A193617ABACC417349AE20413112E6FA4E89A97EA20A9EEEE64B55D39A2192992A274FC1A8\
                          36BA3C23A3FEEBBD454D4423643CE80E2A9AC94FA54CA49F";

/// One RFC 6979 signature: the hash, the message, r and s.
type Rfc6979Signature = (&'static str, &'static str, &'static str, &'static str);

// RFC 6979 A.2.5: the P-256 key pair, and the SHA-256, SHA-384 and
// SHA-512 signatures of "sample" and "test".
const A25_X: &str = "C9AFA9D845BA75166B5C215767B1D6934E50C3DB36E89B127B8A622B120F6721";
const A25_UX: &str = "60FED4BA255A9D31C961EB74C6356D68C049B8923B61FA6CE669622E60F29FB6";
const A25_UY: &str = "7903FE1008B8BC99A41AE9E95628BC64F2F1B20C2D7E9F5177A3C294D4462299";
const A25_SIGNATURES: [Rfc6979Signature; 6] = [
  (
    "SHA-256",
    "sample",
    "EFD48B2AACB6A8FD1140DD9CD45E81D69D2C877B56AAF991C34D0EA84EAF3716",
    "F7CB1C942D657C41D436C7A1B6E29F65F3E900DBB9AFF4064DC4AB2F843ACDA8",
  ),
  (
    "SHA-384",
    "sample",
    "0EAFEA039B20E9B42309FB1D89E213057CBF973DC0CFC8F129EDDDC800EF7719",
    "4861F0491E6998B9455193E34E7B0D284DDD7149A74B95B9261F13ABDE940954",
  ),
  (
    "SHA-512",
    "sample",
    "8496A60B5E9B47C825488827E0495B0E3FA109EC4568FD3F8D1097678EB97F00",
    "2362AB1ADBE2B8ADF9CB9EDAB740EA6049C028114F2460F96554F61FAE3302FE",
  ),
  (
    "SHA-256",
    "test",
    "F1ABB023518351CD71D881567B1EA663ED3EFCF6C5132B354F28D3B0B7D38367",
    "019F4113742A2B14BD25926B49C649155F267E60D3814B4C0CC84250E46F0083",
  ),
  (
    "SHA-384",
    "test",
    "83910E8B48BB0C74244EBDF7F07A1C5413D61472BD941EF3920E623FBCCEBEB6",
    "8DDBEC54CF8CD5874883841D712142A56A8D0F218F5003CB0296B6B509619F2C",
  ),
  (
    "SHA-512",
    "test",
    "461D93F31B6540894788FD206C07CFA0CC35F46FA3C91816FFF1040AD1581A04",
    "39AF9F15DE0DB8D97E72719C74820D304CE5226E32DEDAE67519E840D1194E55",
  ),
];

// RFC 6979 A.2.6: the P-384 key pair and its signatures, as above.
const A26_X: &str = "6B9D3DAD2E1B8C1C05B19875B6659F4DE23C3B667BF297BA9AA47740787137D8\
                     96D5724E4C70A825F872C9EA60D2EDF5";
const A26_UX: &str = "EC3A4E415B4E19A4568618029F427FA5DA9A8BC4AE92E02E06AAE5286B300C64\
                      DEF8F0EA9055866064A254515480BC13";
const A26_UY: &str = "8015D9B72D7D57244EA8EF9AC0C621896708A59367F9DFB9F54CA84B3F1C9DB1\
                      288B231C3AE0D4FE7344FD2533264720";
const A26_SIGNATURES: [Rfc6979Signature; 6] = [
  (
    "SHA-256",
    "sample",
    "21B13D1E013C7FA1392D03C5F99AF8B30C570C6F98D4EA8E354B63A21D3DAA33BDE1E888E63355D92FA2B3C36D8FB2CD",
    "F3AA443FB107745BF4BD77CB3891674632068A10CA67E3D45DB2266FA7D1FEEBEFDC63ECCD1AC42EC0CB8668A4FA0AB0",
  ),
  (
    "SHA-384",
    "sample",
    "94EDBB92A5ECB8AAD4736E56C691916B3F88140666CE9FA73D64C4EA95AD133C81A648152E44ACF96E36DD1E80FABE46",
    "99EF4AEB15F178CEA1FE40DB2603138F130E740A19624526203B6351D0A3A94FA329C145786E679E7B82C71A38628AC8",
  ),
  (
    "SHA-512",
    "sample",
    "ED0959D5880AB2D869AE7F6C2915C6D60F96507F9CB3E047C0046861DA4A799CFE30F35CC900056D7C99CD7882433709",
    "512C8CCEEE3890A84058CE1E22DBC2198F42323CE8ACA9135329F03C068E5112DC7CC3EF3446DEFCEB01A45C2667FDD5",
  ),
  (
    "SHA-256",
    "test",
    "6D6DEFAC9AB64DABAFE36C6BF510352A4CC27001263638E5B16D9BB51D451559F918EEDAF2293BE5B475CC8F0188636B",
    "2D46F3BECBCC523D5F1A1256BF0C9B024D879BA9E838144C8BA6BAEB4B53B47D51AB373F9845C0514EEFB14024787265",
  ),
  (
    "SHA-384",
    "test",
    "8203B63D3C853E8D77227FB377BCF7B7B772E97892A80F36AB775D509D7A5FEB0542A7F0812998DA8F1DD3CA3CF023DB",
    "DDD0760448D42D8A43AF45AF836FCE4DE8BE06B485E9B61B827C2F13173923E06A739F040649A667BF3B828246BAA5A5",
  ),
  (
    "SHA-512",
    "test",
    "A0D5D090C9980FAF3C2CE57B7AE951D31977DD11C775D314AF55F76C676447D06FB6495CD21B4B6E340FC236584FB277",
    "976984E59B4C77B0E8E4460DCA3D9F20E07B9BB1F63BEEFAF576F6B2E8B224634A2092CD3792E0159AD9CEE37659C736",
  ),
];

// RFC 7515 A.3: the ES256 JWK, the JWS Signing Input and the signature.
const RFC7515_X: &str = "f83OJ3D2xF1Bg8vub9tLe1gHMzV76e8Tus9uPHvRVEU";
const RFC7515_Y: &str = "x_FEzRu9m36HLN_tue659LNpXW6pCyStikYjKIWI5a0";
const RFC7515_D: &str = "jpsQnnGQmL-YBIffH1136cspYG6-0iY7X1fCE9-E9LI";
const RFC7515_SIGNING_INPUT: &str =
  "eyJhbGciOiJFUzI1NiJ9.eyJpc3MiOiJqb2UiLA0KICJleHAiOjEzMDA4MTkzODAsDQogImh0dHA6Ly9leGFt\
                                     cGxlLmNvbS9pc19yb290Ijp0cnVlfQ";
const RFC7515_SIGNATURE: &str =
  "DtEhU3ljbEg8L38VWAfUAqOyKAM6-Xx-F4GawxaepmXFCgfTjDxw5djxLa8ISlSApmWQxfKTUJqPP3-Kg6NU1Q";

/// The uncompressed point of `ux` and `uy`.
fn point_of(ux: &str, uy: &str) -> Vec<u8> {
  [vec![0x04], unhex(ux), unhex(uy)].concat()
}

/// The compressed form of uncompressed `point`.
fn compressed(point: &[u8]) -> Vec<u8> {
  let coordinate = (point.len() - 1) / 2;
  let y_is_odd = point[point.len() - 1] & 1 == 1;
  [vec![if y_is_odd { 0x03 } else { 0x02 }], point[1..=coordinate].to_vec()].concat()
}

#[test]
fn digest_known_vectors() {
  for (name, expected) in
    [("SHA-1", SHA1_ABC), ("SHA-256", SHA256_ABC), ("SHA-384", SHA384_ABC), ("SHA-512", SHA512_ABC)]
  {
    let result = digest(&AlgorithmParams::named(name), b"abc").expect("digest");
    assert_eq!(hex(&result), expected.to_lowercase(), "{name}");
  }
}

#[test]
fn digest_name_is_ascii_case_insensitive() {
  assert_eq!(hex(&digest(&AlgorithmParams::named("sha-256"), b"abc").expect("sha-256")), SHA256_ABC.to_lowercase());
  // U+017F LATIN SMALL LETTER LONG S upper-cases to "S" in Unicode, not in
  // ASCII: the name does not match.
  let long_s = digest(&AlgorithmParams::named("\u{17F}ha-256"), b"abc");
  assert!(matches!(long_s, Err(CryptoError::NotSupported(_))), "{long_s:?}");
  assert!(matches!(digest(&AlgorithmParams::named("MD5"), b""), Err(CryptoError::NotSupported(_))));
}

#[test]
fn lookup_table() {
  assert_eq!(lookup(Operation::GenerateKey, "ecdsa").expect("ECDSA").name, "ECDSA");
  assert_eq!(lookup(Operation::ImportKey, "hmac").expect("HMAC").name, "HMAC");
  assert_eq!(lookup(Operation::Sign, "Ecdsa").expect("ECDSA").members[0].kind, MemberType::HashAlgorithm);
  assert!(lookup(Operation::Verify, "HMAC").expect("HMAC").members.is_empty());
  assert_eq!(lookup(Operation::Digest, "sha-1").expect("SHA-1").name, "SHA-1");
  let hmac = lookup(Operation::GenerateKey, "HMAC").expect("HMAC");
  let keys: Vec<&str> = hmac.members.iter().map(|member| member.key).collect();
  assert_eq!(keys, ["hash", "length"]);
  assert!(hmac.members[0].required && !hmac.members[1].required);
  for op in [
    Operation::Encrypt,
    Operation::Decrypt,
    Operation::DeriveBits,
    Operation::DeriveKey,
    Operation::WrapKey,
    Operation::UnwrapKey,
  ] {
    assert!(matches!(lookup(op, "ECDSA"), Err(CryptoError::NotSupported(_))));
  }
  assert!(matches!(lookup(Operation::Digest, "ECDSA"), Err(CryptoError::NotSupported(_))));
  assert!(matches!(lookup(Operation::GenerateKey, "AES-GCM"), Err(CryptoError::NotSupported(_))));
  assert_eq!(Operation::parse("generateKey"), Some(Operation::GenerateKey));
  assert_eq!(Operation::parse("exportKey"), None);
}

#[test]
fn fill_random_cap() {
  let mut full = vec![0u8; MAX_RANDOM_BYTES];
  fill_random(&mut full).expect("the cap fills");
  assert!(full.iter().any(|b| *b != 0));
  let mut over = vec![0u8; MAX_RANDOM_BYTES + 1];
  assert!(matches!(fill_random(&mut over), Err(CryptoError::QuotaExceeded(_))));
  fill_random(&mut []).expect("nothing fills");
}

#[test]
fn random_uuid_is_v4() {
  /// The hyphenated form's length and its version and variant positions.
  const UUID_TEXT_LEN: usize = 36;
  const VERSION_AT: usize = 14;
  const VARIANT_AT: usize = 19;
  let first = random_uuid().expect("a uuid");
  assert_eq!(first.len(), UUID_TEXT_LEN);
  assert_eq!(&first[VERSION_AT..=VERSION_AT], "4");
  assert!("89ab".contains(&first[VARIANT_AT..=VARIANT_AT]), "{first}");
  assert!(first.chars().all(|c| c == '-' || c.is_ascii_digit() || ('a'..='f').contains(&c)), "{first}");
  assert_ne!(first, random_uuid().expect("a second uuid"));
}

#[test]
fn ecdsa_verifies_rfc6979_a25_and_a26() {
  let cases = [(P256, point_of(A25_UX, A25_UY), &A25_SIGNATURES), (P384, point_of(A26_UX, A26_UY), &A26_SIGNATURES)];
  for (curve, point, signatures) in cases {
    let public = import_on(curve, KeyFormat::Raw, &point, true, &[KeyUsage::Verify]).expect("import raw");
    for (hash, message, r, s) in signatures {
      let params = ecdsa_params(hash);
      let mut signature = [unhex(r), unhex(s)].concat();
      assert!(verify(&params, &public, &signature, message.as_bytes()).expect("verify"), "{curve} {hash} {message}");
      signature[0] ^= 1;
      assert!(!verify(&params, &public, &signature, message.as_bytes()).expect("verify a flipped bit"));
      assert!(!verify(&params, &public, &signature[1..], message.as_bytes()).expect("verify a short one"));
    }
    let sha1 = verify(&ecdsa_params("SHA-1"), &public, &[0; P256_SIGNATURE_LEN], b"sample");
    assert!(matches!(sha1, Err(CryptoError::NotSupported(_))), "{curve}: {sha1:?}");
  }
}

#[test]
fn ecdsa_round_trip() {
  for (curve, signature_len) in [(P256, P256_SIGNATURE_LEN), (P384, P384_SIGNATURE_LEN)] {
    let (public, private) = generate_pair(curve, false);
    assert_eq!(private.usages().iter().collect::<Vec<_>>(), [KeyUsage::Sign]);
    assert_eq!(public.usages().iter().collect::<Vec<_>>(), [KeyUsage::Verify]);
    assert!(public.extractable() && !private.extractable());
    for hash in ["SHA-256", "SHA-384", "SHA-512"] {
      let params = ecdsa_params(hash);
      let signature = sign(&params, &private, b"message").expect("sign");
      assert_eq!(signature.len(), signature_len, "{curve} {hash}");
      assert!(verify(&params, &public, &signature, b"message").expect("verify"));
      assert!(!verify(&params, &public, &signature, b"messagf").expect("verify other data"));
    }
    let params = ecdsa_params("SHA-256");
    assert!(matches!(sign(&params, &public, b"m"), Err(CryptoError::InvalidAccess(_))));
    assert!(matches!(verify(&params, &private, &[0; P256_SIGNATURE_LEN], b"m"), Err(CryptoError::InvalidAccess(_))));
    assert!(matches!(sign(&ecdsa_params("SHA-1"), &private, b"m"), Err(CryptoError::NotSupported(_))));
    let hmac = AlgorithmParams::named("HMAC");
    assert!(matches!(sign(&hmac, &private, b"m"), Err(CryptoError::InvalidAccess(_))));
  }
}

#[test]
fn export_layouts() {
  let cases = [
    (P256, P256_POINT_LEN, P256_SPKI_LEN, P256_SPKI_PREFIX, P256_PKCS8_LEN, P256_PARAMETERS_FIELD),
    (P384, P384_POINT_LEN, P384_SPKI_LEN, P384_SPKI_PREFIX, P384_PKCS8_LEN, P384_PARAMETERS_FIELD),
  ];
  for (curve, point_len, spki_len, spki_prefix, pkcs8_len, parameters) in cases {
    let (public, private) = generate_pair(curve, true);
    let raw = exported_bytes(KeyFormat::Raw, &public);
    assert_eq!(raw.len(), point_len, "{curve}");
    assert_eq!(raw[0], 0x04);
    let spki = exported_bytes(KeyFormat::Spki, &public);
    assert_eq!(spki.len(), spki_len, "{curve}");
    assert_eq!(hex(&spki[..spki_len - point_len]), spki_prefix);
    assert_eq!(&spki[spki_len - point_len..], &raw[..]);
    let again = import_on(curve, KeyFormat::Spki, &spki, true, &[KeyUsage::Verify]).expect("import spki");
    assert_eq!(exported_bytes(KeyFormat::Raw, &again), raw);
    // The standard's PKCS#8: the ECPrivateKey holds [0] the curve and [1]
    // the uncompressed public key, at its end.
    let pkcs8 = exported_bytes(KeyFormat::Pkcs8, &private);
    assert_eq!(pkcs8.len(), pkcs8_len, "{curve}");
    let text = hex(&pkcs8);
    assert!(text.contains(parameters), "{curve}: {text}");
    let public_field = hex(&tlv(PUBLIC_KEY_FIELD, &tlv(BIT_STRING, &[&[0][..], &raw[..]].concat())));
    assert!(text.ends_with(&public_field), "{curve}: {text}");
    let read = import_on(curve, KeyFormat::Pkcs8, &pkcs8, true, &[KeyUsage::Sign]).expect("import pkcs8");
    assert_eq!(exported_bytes(KeyFormat::Pkcs8, &read), pkcs8);
    assert_eq!(read.secret_material(), private.secret_material());
  }
}

#[test]
fn pkcs8_without_or_with_a_compressed_public_key() {
  let cases = [(P256, SECP256R1, A25_X, point_of(A25_UX, A25_UY)), (P384, SECP384R1, A26_X, point_of(A26_UX, A26_UY))];
  for (curve, oid, x, point) in cases {
    // The scalar alone (no [0], no [1]): the point is computed, and the
    // export carries it.
    let bare = pkcs8_of(oid, &unhex(x), None, None);
    let key = import_on(curve, KeyFormat::Pkcs8, &bare, true, &[KeyUsage::Sign]).expect("the scalar alone");
    let export = exported_bytes(KeyFormat::Pkcs8, &key);
    assert!(hex(&export).ends_with(&hex(&point)), "{curve}");
    let jwk = exported_jwk(&key);
    assert_eq!(unb64url(jwk.x.as_deref().expect("x")), point[1..=(point.len() - 1) / 2]);
    // A compressed public key: the export has it uncompressed.
    let short = pkcs8_of(oid, &unhex(x), Some(oid), Some(&compressed(&point)));
    let key = import_on(curve, KeyFormat::Pkcs8, &short, true, &[KeyUsage::Sign]).expect("a compressed public key");
    assert_eq!(exported_bytes(KeyFormat::Pkcs8, &key), export);
  }
}

// RFC 5903 section 3.1: P-256 (the 256-bit random ECP group), y^2 = x^3 -
// 3x + b over the prime p, its order and its generator.
const P256_P: &str = "FFFFFFFF 00000001 00000000 00000000 00000000 FFFFFFFF FFFFFFFF FFFFFFFF";
const P256_B: &str = "5AC635D8 AA3A93E7 B3EBBD55 769886BC 651D06B0 CC53B0F6 3BCE3C3E 27D2604B";
const P256_ORDER: &str = "FFFFFFFF 00000000 FFFFFFFF FFFFFFFF BCE6FAAD A7179E84 F3B9CAC2 FC632551";
const P256_GX: &str = "6B17D1F2 E12C4247 F8BCE6E5 63A440F2 77037D81 2DEB33A0 F4A13945 D898C296";
const P256_GY: &str = "4FE342E2 FE1A7F9B 8EE7EB4A 7C0F9E16 2BCE3357 6B315ECE CBB64068 37BF51F5";
/// a = -3 mod p: p with its last byte 0xFF less three.
const P256_A: &str = "FFFFFFFF 00000001 00000000 00000000 00000000 FFFFFFFF FFFFFFFF FFFFFFFC";
/// RFC 3279's prime-field OID (1.2.840.10045.1.1).
const PRIME_FIELD: &str = "2a8648ce3d0101";

/// A positive DER INTEGER of big-endian `bytes` (a leading zero byte when
/// the top bit is set).
fn positive_integer(bytes: &[u8]) -> Vec<u8> {
  /// The sign bit of the first content byte.
  const SIGN_BIT: u8 = 0x80;
  let content = if bytes[0] & SIGN_BIT != 0 { [&[0][..], bytes].concat() } else { bytes.to_vec() };
  tlv(INTEGER, &content)
}

/// RFC 3279's ECParameters (specifiedCurve) of P-256: the explicit form of
/// the named curve, from RFC 5903's values.
fn p256_specified_curve() -> Vec<u8> {
  specified_curve(P256_B)
}

/// ECParameters with P-256's values and curve coefficient `b`.
fn specified_curve(b: &str) -> Vec<u8> {
  let field = tlv(SEQUENCE, &[tlv(OBJECT_ID, &unhex(PRIME_FIELD)), positive_integer(&unhex(P256_P))].concat());
  let curve = tlv(SEQUENCE, &[tlv(OCTET_STRING, &unhex(P256_A)), tlv(OCTET_STRING, &unhex(b))].concat());
  let base = tlv(OCTET_STRING, &point_of(P256_GX, P256_GY));
  tlv(
    SEQUENCE,
    &[tlv(INTEGER, &[1]), field, curve, base, positive_integer(&unhex(P256_ORDER)), tlv(INTEGER, &[1])].concat(),
  )
}

#[test]
fn pkcs8_with_explicit_curve_parameters() {
  // The ECPrivateKey's [0] holds P-256 in its explicit form, the outer
  // algorithm names it: AWS-LC matches the explicit form to the named
  // curve, as BoringSSL does (the leniency crypto.d.ts states).
  let mut ec = tlv(INTEGER, &[1]);
  ec.extend(tlv(OCTET_STRING, &unhex(A25_X)));
  ec.extend(tlv(PARAMETERS_FIELD, &p256_specified_curve()));
  let algorithm =
    tlv(SEQUENCE, &[tlv(OBJECT_ID, &unhex(ID_EC_PUBLIC_KEY)), tlv(OBJECT_ID, &unhex(SECP256R1))].concat());
  let der = tlv(SEQUENCE, &[tlv(INTEGER, &[0]), algorithm, tlv(OCTET_STRING, &tlv(SEQUENCE, &ec))].concat());
  let key = import_bytes(KeyFormat::Pkcs8, &der, true, &[KeyUsage::Sign]).expect("explicit P-256 parameters");
  assert_eq!(key.secret_material().map(|d| d.to_vec()), Some(unhex(A25_X)));
  // The export names the curve.
  let export = hex(&exported_bytes(KeyFormat::Pkcs8, &key));
  assert!(export.contains(P256_PARAMETERS_FIELD), "{export}");
  // The [0] is read, not skipped: another b is another curve.
  let mut other = tlv(INTEGER, &[1]);
  other.extend(tlv(OCTET_STRING, &unhex(A25_X)));
  other.extend(tlv(PARAMETERS_FIELD, &specified_curve(&P256_B.replace("604B", "604C"))));
  let algorithm =
    tlv(SEQUENCE, &[tlv(OBJECT_ID, &unhex(ID_EC_PUBLIC_KEY)), tlv(OBJECT_ID, &unhex(SECP256R1))].concat());
  let der = tlv(SEQUENCE, &[tlv(INTEGER, &[0]), algorithm, tlv(OCTET_STRING, &tlv(SEQUENCE, &other))].concat());
  assert!(is_data(import_bytes(KeyFormat::Pkcs8, &der, true, &[KeyUsage::Sign])));
  // The explicit form of P-256 under a P-384 key is another curve.
  let mut p384 = tlv(INTEGER, &[1]);
  p384.extend(tlv(OCTET_STRING, &unhex(A26_X)));
  p384.extend(tlv(PARAMETERS_FIELD, &p256_specified_curve()));
  let algorithm =
    tlv(SEQUENCE, &[tlv(OBJECT_ID, &unhex(ID_EC_PUBLIC_KEY)), tlv(OBJECT_ID, &unhex(SECP384R1))].concat());
  let der = tlv(SEQUENCE, &[tlv(INTEGER, &[0]), algorithm, tlv(OCTET_STRING, &tlv(SEQUENCE, &p384))].concat());
  assert!(is_data(import_on(P384, KeyFormat::Pkcs8, &der, true, &[KeyUsage::Sign])));
}

#[test]
fn pkcs8_rejects() {
  let (_, private) = generate_pair(P256, true);
  let pkcs8 = exported_bytes(KeyFormat::Pkcs8, &private);
  let sign_only = [KeyUsage::Sign];
  let mut trailing = pkcs8.clone();
  trailing.push(0);
  assert!(is_data(import_bytes(KeyFormat::Pkcs8, &trailing, true, &sign_only)));
  // A P-256 key read as P-384.
  assert!(is_data(import_on(P384, KeyFormat::Pkcs8, &pkcs8, true, &sign_only)));
  // The ECPrivateKey's parameters name another curve than the outer ones.
  let text = hex(&pkcs8);
  let other = unhex(&text.replacen(P256_PARAMETERS_FIELD, "a00a06082a8648ce3d030108", 1));
  assert!(is_data(import_bytes(KeyFormat::Pkcs8, &other, true, &sign_only)));
  // Another key's public point beside this key's scalar.
  let (other_public, _) = generate_pair(P256, true);
  let mut mismatched = pkcs8.clone();
  let at = mismatched.len() - P256_POINT_LEN;
  mismatched[at..].copy_from_slice(&exported_bytes(KeyFormat::Raw, &other_public));
  assert!(is_data(import_bytes(KeyFormat::Pkcs8, &mismatched, true, &sign_only)));
}

#[test]
fn spki_gate() {
  let point = point_of(A25_UX, A25_UY);
  let curve_oid = || Some(tlv(OBJECT_ID, &unhex(SECP256R1)));
  import_bytes(KeyFormat::Spki, &spki_of(curve_oid(), &point), true, &[]).expect("a P-256 SPKI");
  let mut trailing = spki_of(curve_oid(), &point);
  trailing.push(0);
  assert!(is_data(import_bytes(KeyFormat::Spki, &trailing, true, &[])));
  assert!(is_data(import_bytes(KeyFormat::Spki, &spki_of(None, &point), true, &[])));
  assert!(is_data(import_bytes(KeyFormat::Spki, &spki_of(Some(tlv(NULL_TAG, &[])), &point), true, &[])));
  // A P-256 key requested as P-384, and the reverse.
  assert!(is_data(import_on(P384, KeyFormat::Spki, &spki_of(curve_oid(), &point), true, &[])));
  let p384 = spki_of(Some(tlv(OBJECT_ID, &unhex(SECP384R1))), &point_of(A26_UX, A26_UY));
  import_on(P384, KeyFormat::Spki, &p384, true, &[]).expect("a P-384 SPKI");
  assert!(is_data(import_bytes(KeyFormat::Spki, &p384, true, &[])));
  // P-521 is not supported, whatever the data.
  let p521 = import_on("P-521", KeyFormat::Spki, &p384, true, &[]);
  assert!(matches!(p521, Err(CryptoError::NotSupported(_))), "{p521:?}");
}

#[test]
fn points() {
  let point = point_of(A25_UX, A25_UY);
  // Compressed: accepted, exported uncompressed.
  let key = import_bytes(KeyFormat::Raw, &compressed(&point), true, &[KeyUsage::Verify]).expect("compressed");
  assert_eq!(exported_bytes(KeyFormat::Raw, &key), point);
  let p384 = point_of(A26_UX, A26_UY);
  let key = import_on(P384, KeyFormat::Raw, &compressed(&p384), true, &[]).expect("compressed P-384");
  assert_eq!(exported_bytes(KeyFormat::Raw, &key), p384);
  // Hybrid forms, the identity, SPKI bytes as raw, a short point, a point
  // of the other curve, a point off the curve.
  let hybrid = |tag: u8| [vec![tag], point[1..].to_vec()].concat();
  let spki = exported_bytes(KeyFormat::Spki, &key);
  let mut off = point.clone();
  off[P256_POINT_LEN - 1] ^= 1;
  for (what, bytes) in [
    ("hybrid 06", hybrid(0x06)),
    ("hybrid 07", hybrid(0x07)),
    ("identity", vec![0]),
    ("spki", spki),
    ("short", point[..P256_POINT_LEN - 1].to_vec()),
    ("P-384 point", p384.clone()),
    ("off the curve", off.clone()),
  ] {
    assert!(is_data(import_bytes(KeyFormat::Raw, &bytes, true, &[])), "{what}");
  }
  let jwk = Jwk { x: Some(b64url(&off[1..P256_X_END])), y: Some(b64url(&off[P256_X_END..])), ..rfc7515_jwk(false) };
  assert!(is_data(import_jwk(jwk, true, &[])));
}

fn rfc7515_jwk(private: bool) -> Jwk {
  Jwk {
    kty: Some("EC".into()),
    crv: Some(P256.into()),
    x: Some(RFC7515_X.into()),
    y: Some(RFC7515_Y.into()),
    d: private.then(|| Zeroizing::new(RFC7515_D.to_string())),
    ..Jwk::default()
  }
}

#[test]
fn jwk_rfc7515_a3() {
  let private = import_jwk(rfc7515_jwk(true), true, &[KeyUsage::Sign]).expect("import the private JWK");
  let exported = exported_jwk(&private);
  assert_eq!(
    exported,
    Jwk { ext: Some(true), key_ops: Some(vec!["sign".into()]), ..rfc7515_jwk(true) },
    "the export is the JWK with key_ops and ext"
  );
  let public = import_jwk(rfc7515_jwk(false), true, &[KeyUsage::Verify]).expect("import the public JWK");
  let signature = unb64url(RFC7515_SIGNATURE);
  let params = ecdsa_params("SHA-256");
  assert!(verify(&params, &public, &signature, RFC7515_SIGNING_INPUT.as_bytes()).expect("verify"));
  let ours = sign(&params, &private, RFC7515_SIGNING_INPUT.as_bytes()).expect("sign");
  assert!(verify(&params, &public, &ours, RFC7515_SIGNING_INPUT.as_bytes()).expect("verify ours"));
}

#[test]
fn jwk_p384_from_rfc6979_a26() {
  let point = point_of(A26_UX, A26_UY);
  let jwk = |alg: &str, private: bool| Jwk {
    alg: Some(alg.into()),
    kty: Some("EC".into()),
    crv: Some(P384.into()),
    x: Some(b64url(&point[1..=P384_POINT_LEN / 2])),
    y: Some(b64url(&point[1 + P384_POINT_LEN / 2..])),
    d: private.then(|| Zeroizing::new(b64url(&unhex(A26_X)))),
    ..Jwk::default()
  };
  let private = import_jwk_on(P384, jwk("ES384", true), true, &[KeyUsage::Sign]).expect("the A.2.6 key");
  assert_eq!(private.secret_material().map(|d| d.to_vec()), Some(unhex(A26_X)));
  let public = import_jwk_on(P384, jwk("ES384", false), true, &[KeyUsage::Verify]).expect("its public key");
  let params = ecdsa_params("SHA-384");
  let signature = sign(&params, &private, b"sample").expect("sign");
  assert_eq!(signature.len(), P384_SIGNATURE_LEN);
  assert!(verify(&params, &public, &signature, b"sample").expect("verify"));
  for alg in ["ES256", "ES512", "RS256"] {
    assert!(is_data(import_jwk_on(P384, jwk(alg, false), true, &[])), "{alg}");
  }
  // The P-384 JWK requested as P-256.
  assert!(is_data(import_jwk(jwk("ES384", false), true, &[])));
}

#[test]
fn jwk_checks() {
  let verify_only = [KeyUsage::Verify];
  let short_x = b64url(&unb64url(RFC7515_X)[1..]);
  let too_many: Vec<String> = (0..=MAX_JWK_KEY_OPS).map(|i| format!("op{i}")).collect();
  let cases: Vec<(&str, Jwk)> = vec![
    ("kty", Jwk { kty: Some("oct".into()), ..rfc7515_jwk(false) }),
    ("crv", Jwk { crv: Some(P384.into()), ..rfc7515_jwk(false) }),
    ("alg ES384", Jwk { alg: Some("ES384".into()), ..rfc7515_jwk(false) }),
    ("alg RS256", Jwk { alg: Some("RS256".into()), ..rfc7515_jwk(false) }),
    ("use enc", Jwk { key_use: Some("enc".into()), ..rfc7515_jwk(false) }),
    ("duplicate key_ops", Jwk { key_ops: Some(vec!["verify".into(), "verify".into()]), ..rfc7515_jwk(false) }),
    ("key_ops without the usage", Jwk { key_ops: Some(vec!["sign".into()]), ..rfc7515_jwk(false) }),
    ("too many key_ops", Jwk { key_ops: Some(too_many), ..rfc7515_jwk(false) }),
    ("padded x", Jwk { x: Some(format!("{RFC7515_X}=")), ..rfc7515_jwk(false) }),
    ("31-byte x", Jwk { x: Some(short_x), ..rfc7515_jwk(false) }),
    ("no y", Jwk { y: None, ..rfc7515_jwk(false) }),
  ];
  for (what, jwk) in cases {
    assert!(is_data(import_jwk(jwk, true, &verify_only)), "{what}");
  }
  // At the bound, with the usage among the entries, is fine.
  let mut at_bound: Vec<String> = (1..MAX_JWK_KEY_OPS).map(|i| format!("op{i}")).collect();
  at_bound.push("verify".into());
  import_jwk(Jwk { key_ops: Some(at_bound), ..rfc7515_jwk(false) }, true, &verify_only).expect("64 key_ops");
  let not_extractable = Jwk { ext: Some(false), ..rfc7515_jwk(false) };
  assert!(is_data(import_jwk(not_extractable.clone(), true, &verify_only)));
  import_jwk(not_extractable, false, &verify_only).expect("ext false imports a non-extractable key");
  import_jwk(Jwk { alg: Some("ES256".into()), key_use: Some("sig".into()), ..rfc7515_jwk(false) }, true, &verify_only)
    .expect("ES256");
  import_jwk(Jwk { key_use: Some("enc".into()), ..rfc7515_jwk(false) }, true, &[]).expect("no usages");
  // A d that is not the scalar of x and y.
  let other_d = Jwk { d: Some(Zeroizing::new(RFC7515_D.replacen("j", "k", 1))), ..rfc7515_jwk(true) };
  assert!(is_data(import_jwk(other_d, true, &[KeyUsage::Sign])));
}

#[test]
fn usage_rules() {
  let all = [KeyUsage::Sign, KeyUsage::Verify];
  let p256 = ecdsa_key_params(P256);
  let syntax = |result: Result<Generated, CryptoError>| matches!(result, Err(CryptoError::Syntax(_)));
  assert!(syntax(generate_key(&p256, true, usages(&[KeyUsage::Encrypt]))));
  // A pair whose private key gets no usage.
  assert!(syntax(generate_key(&p256, true, usages(&[KeyUsage::Verify]))));
  assert!(syntax(generate_key(&hmac_key_params("SHA-256", None), true, usages(&[]))));
  let point = point_of(A25_UX, A25_UY);
  let syntax_import = |result: Result<Key, CryptoError>| matches!(result, Err(CryptoError::Syntax(_)));
  assert!(syntax_import(import_bytes(KeyFormat::Raw, &point, true, &[KeyUsage::Sign])));
  assert!(syntax_import(import_jwk(rfc7515_jwk(false), true, &[KeyUsage::Sign])));
  assert!(syntax_import(import_jwk(rfc7515_jwk(true), true, &[KeyUsage::Verify])));
  assert!(syntax_import(import_jwk(rfc7515_jwk(true), true, &[])));
  import_bytes(KeyFormat::Raw, &point, true, &[]).expect("a public key without usages");
  let names: Vec<String> = ["verify", "sign", "verify"].map(String::from).to_vec();
  let parsed = KeyUsages::parse(&names).expect("parse");
  assert_eq!(parsed.iter().collect::<Vec<_>>(), all);
  assert!(matches!(KeyUsages::parse(&["Sign".to_string()]), Err(CryptoError::Type(_))));
  for curve in ["P-521", "curve25519"] {
    let params = ecdsa_key_params(curve);
    assert!(matches!(generate_key(&params, true, usages(&all)), Err(CryptoError::NotSupported(_))), "{curve}");
    let other = import_key(KeyFormat::Raw, KeyData::Bytes(&point), &params, true, usages(&[]));
    assert!(matches!(other, Err(CryptoError::NotSupported(_))), "{curve}");
  }
}

#[test]
fn non_extractable_holds_no_exportable_material() {
  let der = pkcs8_of(SECP256R1, &unhex(A25_X), None, None);
  let sealed = import_bytes(KeyFormat::Pkcs8, &der, false, &[KeyUsage::Sign]).expect("sealed");
  assert!(sealed.secret_material().is_none());
  let open = import_bytes(KeyFormat::Pkcs8, &der, true, &[KeyUsage::Sign]).expect("exportable");
  assert_eq!(open.secret_material().map(|d| d.to_vec()), Some(unhex(A25_X)));
  let (public, private) = generate_pair(P384, false);
  assert!(private.secret_material().is_none() && public.secret_material().is_none());
  let hmac = |extractable: bool| {
    import_key(
      KeyFormat::Raw,
      KeyData::Bytes(b"Jefe"),
      &hmac_key_params("SHA-256", None),
      extractable,
      usages(&[KeyUsage::Sign]),
    )
    .expect("an HMAC key")
  };
  assert!(hmac(false).secret_material().is_none());
  assert_eq!(hmac(true).secret_material().map(|k| k.to_vec()), Some(b"Jefe".to_vec()));
}

#[test]
fn export_non_extractable_is_invalid_access() {
  let (_, private) = generate_pair(P256, false);
  for format in KeyFormat::ALL {
    assert!(matches!(export_key(format, &private), Err(CryptoError::InvalidAccess(_))), "{}", format.name());
  }
  let (public, private) = generate_pair(P256, true);
  assert!(matches!(export_key(KeyFormat::Raw, &private), Err(CryptoError::InvalidAccess(_))));
  assert!(matches!(export_key(KeyFormat::Spki, &private), Err(CryptoError::InvalidAccess(_))));
  assert!(matches!(export_key(KeyFormat::Pkcs8, &public), Err(CryptoError::InvalidAccess(_))));
  let not_extractable =
    import_bytes(KeyFormat::Raw, &point_of(A25_UX, A25_UY), false, &[KeyUsage::Verify]).expect("a public key");
  assert!(matches!(export_key(KeyFormat::Raw, &not_extractable), Err(CryptoError::InvalidAccess(_))));
}

fn hmac_import_raw(hash: &str, key: &[u8], length: Option<u32>) -> Result<Key, CryptoError> {
  import_key(
    KeyFormat::Raw,
    KeyData::Bytes(key),
    &hmac_key_params(hash, length),
    true,
    usages(&[KeyUsage::Sign, KeyUsage::Verify]),
  )
}

// RFC 4231 section 4.3, test case 2.
const RFC4231_KEY: &str = "4a656665";
const RFC4231_DATA: &str = "7768617420646f2079612077616e7420666f72206e6f7468696e673f";
const RFC4231_SHA256: &str = "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843";
const RFC4231_SHA384: &str =
  "af45d2e376484031617f78d2b58a6b1b9c7ef464f5a01b47e42ec3736322445e8e2240ca5e69e2c78b3239ecfab21649";
const RFC4231_SHA512: &str = "164b7a7bfcf819e2e395fbe73b56e0a387bd64222e831fd610270cd7ea2505549758bf75c05a994a\
                              6d034f65f8f0e6fdcaeab1a34d4a6b4b636e070a38bce737";

#[test]
fn hmac_rfc4231() {
  let data = unhex(RFC4231_DATA);
  for (hash, expected) in [("SHA-256", RFC4231_SHA256), ("SHA-384", RFC4231_SHA384), ("SHA-512", RFC4231_SHA512)] {
    let key = hmac_import_raw(hash, &unhex(RFC4231_KEY), None).expect("import");
    let params = AlgorithmParams::named("HMAC");
    let tag = sign(&params, &key, &data).expect("sign");
    assert_eq!(hex(&tag), expected, "{hash}");
    assert!(verify(&params, &key, &tag, &data).expect("verify"));
    let mut wrong = tag.clone();
    wrong[0] ^= 1;
    assert!(!verify(&params, &key, &wrong, &data).expect("verify a wrong tag"));
  }
}

#[test]
fn hmac_rfc2202_sha1() {
  // RFC 2202 section 3, test case 2.
  let key = hmac_import_raw("SHA-1", b"Jefe", None).expect("import");
  let tag = sign(&AlgorithmParams::named("HMAC"), &key, b"what do ya want for nothing?").expect("sign");
  assert_eq!(hex(&tag), "effcdf6ae5eb2fa2d27416d5f184df9c259a7c79");
}

fn hmac_length(key: &Key) -> u32 {
  match key.algorithm() {
    crate::crypto::KeyAlgorithm::Hmac { length, .. } => length,
    other => panic!("an HMAC key: {other:?}"),
  }
}

fn hmac_generate(hash: &str, length: Option<u32>) -> Result<Key, CryptoError> {
  match generate_key(&hmac_key_params(hash, length), true, usages(&[KeyUsage::Sign]))? {
    Generated::Key(key) => Ok(key),
    Generated::Pair { .. } => panic!("HMAC generates one key"),
  }
}

#[test]
fn hmac_lengths() {
  for (hash, bits) in [("SHA-1", 512), ("SHA-256", 512), ("SHA-384", 1024), ("SHA-512", 1024)] {
    let key = hmac_generate(hash, None).expect("generate");
    assert_eq!(hmac_length(&key), bits, "{hash}");
    assert_eq!(exported_bytes(KeyFormat::Raw, &key).len() * 8, bits as usize);
  }
  assert!(matches!(hmac_generate("SHA-256", Some(0)), Err(CryptoError::Operation(_))));
  let over = u32::try_from(MAX_RANDOM_BYTES * 8 + 1).expect("fits");
  assert!(matches!(hmac_generate("SHA-256", Some(over)), Err(CryptoError::Operation(_))));
  // A generated key of 12 bits: two bytes, the last four bits cleared.
  for _ in 0..8 {
    let key = hmac_generate("SHA-256", Some(12)).expect("generate 12 bits");
    let bytes = exported_bytes(KeyFormat::Raw, &key);
    assert_eq!(bytes.len(), 2);
    assert_eq!(bytes[1] & 0x0f, 0);
  }
  // Import: the length must be within the last byte of the data.
  let data = [0xff_u8; 4];
  assert_eq!(hmac_length(&hmac_import_raw("SHA-256", &data, None).expect("32 bits")), 32);
  let key = hmac_import_raw("SHA-256", &data, Some(25)).expect("25 bits");
  assert_eq!(hmac_length(&key), 25);
  assert_eq!(exported_bytes(KeyFormat::Raw, &key), [0xff, 0xff, 0xff, 0x80]);
  let data_error = |result: Result<Key, CryptoError>| matches!(result, Err(CryptoError::Data(_)));
  assert!(data_error(hmac_import_raw("SHA-256", &data, Some(33))));
  assert!(data_error(hmac_import_raw("SHA-256", &data, Some(24))));
  assert!(data_error(hmac_import_raw("SHA-256", &data, Some(0))));
  assert!(data_error(hmac_import_raw("SHA-256", &[], None)));
  let spki = import_key(
    KeyFormat::Spki,
    KeyData::Bytes(&data),
    &hmac_key_params("SHA-256", None),
    true,
    usages(&[KeyUsage::Sign]),
  );
  assert!(matches!(spki, Err(CryptoError::NotSupported(_))));
  let key = hmac_import_raw("SHA-256", &data, None).expect("import");
  assert!(matches!(export_key(KeyFormat::Pkcs8, &key), Err(CryptoError::NotSupported(_))));
}

#[test]
fn hmac_zero_length_is_checked_before_the_usages() {
  // Import Key step 1 (a zero length, DataError) comes before step 3 (a
  // usage HMAC cannot have, SyntaxError).
  let result = import_key(
    KeyFormat::Raw,
    KeyData::Bytes(b"Jefe"),
    &hmac_key_params("SHA-256", Some(0)),
    true,
    usages(&[KeyUsage::Encrypt]),
  );
  assert!(matches!(result, Err(CryptoError::Data(_))), "{result:?}");
}

#[test]
fn hmac_jwk() {
  let key = hmac_import_raw("SHA-256", b"Jefe", None).expect("import");
  assert_eq!(
    exported_jwk(&key),
    Jwk {
      alg: Some("HS256".into()),
      ext: Some(true),
      k: Some(Zeroizing::new("SmVmZQ".into())),
      key_ops: Some(vec!["sign".into(), "verify".into()]),
      kty: Some("oct".into()),
      ..Jwk::default()
    }
  );
  let jwk = |alg: Option<&str>| Jwk {
    alg: alg.map(String::from),
    k: Some(Zeroizing::new("SmVmZQ".into())),
    kty: Some("oct".into()),
    ..Jwk::default()
  };
  let import = |jwk: Jwk, hash: &str| {
    import_key(KeyFormat::Jwk, KeyData::Jwk(&jwk), &hmac_key_params(hash, None), true, usages(&[KeyUsage::Sign]))
  };
  import(jwk(Some("HS256")), "SHA-256").expect("HS256");
  import(jwk(None), "SHA-1").expect("no alg");
  assert!(matches!(import(jwk(Some("HS256")), "SHA-384"), Err(CryptoError::Data(_))));
  assert!(matches!(import(Jwk { k: None, ..jwk(None) }, "SHA-256"), Err(CryptoError::Data(_))));
  assert!(matches!(import(Jwk { kty: Some("EC".into()), ..jwk(None) }, "SHA-256"), Err(CryptoError::Data(_))));
}
