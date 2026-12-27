//! SSH keys: making one, reading one, and the identity of a server.

use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use base64::Engine;
use pkcs8::der::asn1::UintRef;
use pkcs8::der::{self, Decode, Header, SliceReader};
use pkcs8::pkcs5::pbes2::Kdf as Pbes2Kdf;
use pkcs8::{EncryptedPrivateKeyInfoRef, PrivateKeyInfoRef};
use russh::keys::key::safe_rng;
use russh::keys::ssh_key::private::{EcdsaKeypair, Ed25519Keypair, KeypairData};
use russh::keys::ssh_key::{self, Kdf, LineEnding};
use russh::keys::{decode_secret_key, EcdsaCurve, HashAlg, PrivateKey, PublicKey};
use tokio::sync::Semaphore;
use zeroize::Zeroizing;

use super::algorithms::{key_type_of, supported_algorithms};
use super::error::{KeyProblem, SshError, SshErrorCode};
use super::{
  SSH_ARGON2_MAX_PASSES, SSH_ARGON2_MAX_WORK_BYTES, SSH_BCRYPT_MAX_ROUNDS, SSH_KDF_MAX_MEMORY_BYTES,
  SSH_KDF_MAX_PARALLELISM, SSH_KEY_TEXT_MAX_BYTES, SSH_PBKDF2_MAX_ITERATIONS, SSH_RSA_MAX_BITS,
};
use crate::value::Value;

/// What `ssh-keygen -l` puts ahead of the digest.
const FINGERPRINT_PREFIX: &str = "SHA256:";
/// The bytes of a SHA-256 digest.
const FINGERPRINT_BYTES: usize = 32;

// ---- The identity of a server -------------------------------------------------

/// A server's key, as it presented it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostKey {
  /// The key format: `ssh-ed25519`, `ecdsa-sha2-nistp256`, `ssh-rsa` for
  /// every RSA key.
  pub key_type: String,
  /// `SHA256:` and unpadded base64, as `ssh-keygen -l` prints it.
  pub fingerprint: String,
  /// The key as one `authorized_keys` line, without a comment.
  pub public_key: String,
}

/// `{ type, fingerprint, publicKey }`.
impl From<HostKey> for Value {
  fn from(key: HostKey) -> Value {
    Value::map([("type", key.key_type), ("fingerprint", key.fingerprint), ("publicKey", key.public_key)])
  }
}

impl HostKey {
  /// Fails on a key that does not encode, which none read from the wire is.
  pub(crate) fn of(key: &PublicKey) -> Result<HostKey, SshError> {
    let info = KeyInfo::of(key, "")?;
    Ok(HostKey { key_type: info.key_type, fingerprint: info.fingerprint, public_key: info.public_key })
  }
}

/// The key a server must present.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostKeyPin {
  fingerprint: String,
  key_type: Option<String>,
}

impl HostKeyPin {
  /// `fingerprint` in the form of `HostKey::fingerprint`. With `key_type`
  /// only keys of that type are asked for, so a server with several keys
  /// presents the pinned one.
  pub fn new(fingerprint: &str, key_type: Option<&str>) -> Result<HostKeyPin, String> {
    let digest = fingerprint.strip_prefix(FINGERPRINT_PREFIX).and_then(|text| STANDARD_NO_PAD.decode(text).ok());
    if digest.is_none_or(|digest| digest.len() != FINGERPRINT_BYTES) {
      return Err(format!(
        "hostKey.fingerprint must be '{FINGERPRINT_PREFIX}' and {FINGERPRINT_BYTES} bytes in unpadded base64, as ssh-keygen -l prints it"
      ));
    }
    if let Some(key_type) = key_type {
      let types = key_types();
      if !types.iter().any(|known| known == key_type) {
        return Err(format!("hostKey.type: unknown key type '{key_type}' (known: {})", types.join(", ")));
      }
    }
    Ok(HostKeyPin { fingerprint: fingerprint.to_string(), key_type: key_type.map(str::to_string) })
  }

  pub fn key_type(&self) -> Option<&str> {
    self.key_type.as_deref()
  }

  pub fn matches(&self, key: &HostKey) -> bool {
    self.fingerprint == key.fingerprint && self.key_type.as_ref().is_none_or(|key_type| *key_type == key.key_type)
  }
}

/// The key formats that `supported_algorithms` signs with.
fn key_types() -> Vec<String> {
  let mut types: Vec<String> = Vec::new();
  for algorithm in &supported_algorithms().host_keys {
    let key_type = key_type_of(algorithm);
    if !types.iter().any(|known| known == key_type) {
      types.push(key_type.to_string());
    }
  }
  types
}

// ---- Making a key ---------------------------------------------------------------

/// The public half of a key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyInfo {
  pub key_type: String,
  /// One `authorized_keys` line, with the key's comment.
  pub public_key: String,
  pub fingerprint: String,
}

impl KeyInfo {
  fn fields(self) -> Vec<(&'static str, String)> {
    vec![("type", self.key_type), ("publicKey", self.public_key), ("fingerprint", self.fingerprint)]
  }

  fn of(key: &PublicKey, comment: &str) -> Result<KeyInfo, SshError> {
    let mut key = key.clone();
    key.set_comment(comment);
    let public_key = key.to_openssh().map_err(|_| {
      SshError::new(SshErrorCode::Protocol, "The public key does not encode as an authorized_keys line")
    })?;
    Ok(KeyInfo {
      key_type: key.algorithm().as_str().to_string(),
      public_key: public_key.trim_end().to_string(),
      fingerprint: key.fingerprint(HashAlg::Sha256).to_string(),
    })
  }
}

/// `{ type, publicKey, fingerprint }`.
impl From<KeyInfo> for Value {
  fn from(info: KeyInfo) -> Value {
    Value::map(info.fields())
  }
}

/// The key types `generate_key` makes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KeyType {
  #[default]
  Ed25519,
  /// For a device whose hardware or rules ask for P-256.
  EcdsaP256,
}

impl KeyType {
  pub fn parse(name: &str) -> Result<KeyType, String> {
    match name {
      "ssh-ed25519" => Ok(KeyType::Ed25519),
      "ecdsa-sha2-nistp256" => Ok(KeyType::EcdsaP256),
      _ => Err(format!("unknown type '{name}' (ssh-ed25519, ecdsa-sha2-nistp256)")),
    }
  }
}

/// A new key. `Debug` does not show the private half.
#[derive(Clone)]
pub struct GeneratedKey {
  pub info: KeyInfo,
  /// The key in OpenSSH's format, not encrypted.
  pub private_key: Zeroizing<String>,
}

impl std::fmt::Debug for GeneratedKey {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.debug_struct("GeneratedKey").field("info", &self.info).finish_non_exhaustive()
  }
}

/// The fields of `KeyInfo`, and `privateKey`: a copy that is not wiped.
impl From<GeneratedKey> for Value {
  fn from(key: GeneratedKey) -> Value {
    let mut fields = key.info.fields();
    fields.push(("privateKey", key.private_key.to_string()));
    Value::map(fields)
  }
}

/// Make a key. `comment` goes into both halves; it is one line. Nothing is
/// stored.
pub fn generate_key(key_type: KeyType, comment: &str) -> Result<GeneratedKey, String> {
  if comment.contains(char::is_control) {
    return Err("the comment has a line break or a control character".to_string());
  }
  let failed = "the key could not be made";
  // Not `PrivateKey::random`: it brings the key generation of every type into
  // the program.
  let mut rng = safe_rng();
  let pair = match key_type {
    KeyType::Ed25519 => KeypairData::from(Ed25519Keypair::random(&mut rng)),
    KeyType::EcdsaP256 => {
      KeypairData::from(EcdsaKeypair::random(&mut rng, EcdsaCurve::NistP256).map_err(|_| failed.to_string())?)
    }
  };
  let key = PrivateKey::new(pair, comment).map_err(|_| failed.to_string())?;
  Ok(GeneratedKey {
    info: KeyInfo::of(key.public_key(), comment).map_err(|_| failed.to_string())?,
    private_key: key.to_openssh(LineEnding::LF).map_err(|_| failed.to_string())?,
  })
}

// ---- Reading a key ----------------------------------------------------------------

/// Read a private key: OpenSSH, PKCS#8, PKCS#1, SEC1 or PPK, encrypted or
/// not. A passphrase for a key without one is not used. Decrypting takes
/// time by design, so this runs on the blocking pool, and one encrypted key
/// at a time in the process. Dropping it returns at once; a read that began
/// goes on to its own end.
pub async fn parse_private_key(text: String, passphrase: Option<String>) -> Result<KeyInfo, SshError> {
  let key = read_private_key(Zeroizing::new(text), passphrase.map(Zeroizing::new)).await?;
  // The comment is the file's, so it can hold anything; an authorized_keys
  // line ends at a line break.
  let comment = key.comment().as_str().unwrap_or_default();
  KeyInfo::of(key.public_key(), if comment.contains(char::is_control) { "" } else { comment })
}

/// The turn to decrypt a key: one at a time, so the memory of several does
/// not add up. A caller that is dropped while it waits leaves the queue.
pub(crate) static DECRYPTION: Semaphore = Semaphore::const_new(1);

/// `parse_private_key`, for the key itself.
pub(crate) async fn read_private_key(
  text: Zeroizing<String>,
  passphrase: Option<Zeroizing<String>>,
) -> Result<PrivateKey, SshError> {
  let (envelope, passphrase) = on_the_pool(move || {
    let envelope = open_envelope(&text)?;
    match (envelope.encrypted, passphrase) {
      // russh takes a passphrase as "decrypt this", and fails on a plain
      // key.
      (false, _) => Ok((envelope, None)),
      (true, Some(passphrase)) => Ok((envelope, Some(passphrase))),
      (true, None) => {
        Err(SshError::key(KeyProblem::Encrypted, "Private key: it is encrypted, and there is no passphrase"))
      }
    }
  })
  .await?;
  // It fails only on a closed semaphore, which this one never is.
  let turn = if passphrase.is_some() { DECRYPTION.acquire().await.ok() } else { None };
  on_the_pool(move || {
    // Held until the work ends, also when nobody waits for the key any more.
    let _turn = turn;
    decode(&envelope, passphrase.as_ref().map(|passphrase| passphrase.as_str()))
  })
  .await
}

async fn on_the_pool<T: Send + 'static>(
  read: impl FnOnce() -> Result<T, SshError> + Send + 'static,
) -> Result<T, SshError> {
  // A panic of a decoder on odd input: the key did not read.
  crate::io_runtime::handle().spawn_blocking(read).await.unwrap_or_else(|_| Err(unreadable("it does not read")))
}

/// The line that starts and ends a PEM block, without its label.
const PEM_BEGIN: &str = "-----BEGIN ";
const PEM_END: &str = "-----END ";
const PEM_TAIL: &str = "-----";
const PPK_HEADER: &str = "PuTTY-User-Key-File-";
/// The version whose passphrase costs one SHA-1 pass; the ones after it use
/// Argon2.
const PPK_VERSION_2: &str = "PuTTY-User-Key-File-2: ";
/// The header of an encrypted PKCS#1 or SEC1 key, and the one cipher of it
/// that decrypts: what `ssh-keygen -m PEM` writes.
const DEK_INFO: &str = "DEK-Info: ";
const DEK_AES_128_CBC: &str = "AES-128-CBC,";

/// rsaEncryption (RFC 8017, A.1).
const RSA_OID: der::oid::ObjectIdentifier = der::oid::ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.1");

/// The largest PKCS#1 or PKCS#8 key: 4655 bytes for RSA with
/// `SSH_RSA_MAX_BITS`, and room for what PKCS#8 and its encryption add.
const DER_MAX_BYTES: usize = 4864;

/// What the outside of a key says, before anything is decrypted.
struct Envelope {
  /// The key without what stands around it in the text.
  text: Zeroizing<String>,
  encrypted: bool,
}

fn unreadable(why: impl std::fmt::Display) -> SshError {
  SshError::key(KeyProblem::Format, format!("Private key: {why}"))
}

fn too_costly(what: &str, cost: u64, max: u64) -> SshError {
  unreadable(format!("its passphrase costs {cost} {what} to check, more than the {max} that are allowed"))
}

/// A form of encryption that is not read. `ssh-keygen -p` writes the key
/// again in one that is.
fn unsupported_encryption() -> SshError {
  unreadable("it is encrypted in a way that is not supported; ssh-keygen -p rewrites it")
}

/// The bits of an RSA key, rounded up to whole bytes; `None` for a key of
/// another type.
pub(crate) fn rsa_bits(key: &PublicKey) -> Option<usize> {
  key.key_data().rsa().map(|key| key.key_size() as usize)
}

fn check_rsa_bits(bits: Option<usize>) -> Result<(), SshError> {
  match bits {
    Some(bits) if bits > SSH_RSA_MAX_BITS => {
      Err(unreadable(format!("its RSA key has {bits} bits, more than the {SSH_RSA_MAX_BITS} that are allowed")))
    }
    _ => Ok(()),
  }
}

fn decode(envelope: &Envelope, passphrase: Option<&str>) -> Result<PrivateKey, SshError> {
  // russh's error is left out: it says which byte of the DER is odd, which
  // helps nobody, and it is not forge's to promise that it holds no key text.
  let key = decode_secret_key(&envelope.text, passphrase).map_err(|_| match passphrase {
    Some(_) => SshError::key(KeyProblem::Passphrase, "Private key: the passphrase does not decrypt it"),
    None => unreadable("it does not read"),
  })?;
  let key_type = key.algorithm();
  if !key_types().iter().any(|known| known == key_type.as_str()) {
    return Err(unreadable(format!("keys of type {} are not supported", key_type.as_str())));
  }
  check_rsa_bits(rsa_bits(key.public_key()))?;
  Ok(key)
}

/// Read the outside of a key: which format, whether it is encrypted, and
/// what its passphrase costs to check. Fails when that is over the bounds: a
/// key is input from outside, and one that asks for 4 GiB ends the process.
fn open_envelope(text: &str) -> Result<Envelope, SshError> {
  if text.len() > SSH_KEY_TEXT_MAX_BYTES {
    return Err(unreadable(format!("the text is longer than {SSH_KEY_TEXT_MAX_BYTES} bytes")));
  }
  let text = text.trim();
  if text.starts_with(PPK_HEADER) {
    return ppk_envelope(text);
  }
  let (label, block) = pem_block(text)?;
  // The headers of an old encrypted key hold a colon, the base64 none.
  let header = |name: &str| block.lines().find_map(|line| line.strip_prefix(name)).map(str::trim);
  let body = || -> Result<Zeroizing<Vec<u8>>, SshError> {
    let base64: Zeroizing<String> =
      Zeroizing::new(block.lines().filter(|line| !line.starts_with(PEM_TAIL) && !line.contains(':')).collect());
    STANDARD.decode(base64.as_str()).map(Zeroizing::new).map_err(|_| unreadable("its base64 is damaged"))
  };
  let encrypted = match (label.as_str(), header(DEK_INFO)) {
    ("OPENSSH PRIVATE KEY", None) => openssh_encrypted(&body()?)?,
    ("ENCRYPTED PRIVATE KEY", None) => {
      let der = body()?;
      check_der_size(&der)?;
      check_pkcs8_encryption(&der)?;
      true
    }
    // russh reads both labels alike.
    ("PRIVATE KEY" | "EC PRIVATE KEY", None) => {
      let der = body()?;
      let rsa = PrivateKeyInfoRef::from_der(&der).ok().filter(|info| info.algorithm.oid == RSA_OID);
      check_rsa_bits(rsa.and_then(|info| pkcs1_bits(info.private_key.as_bytes()).ok()))?;
      check_der_size(&der)?;
      false
    }
    ("RSA PRIVATE KEY", None) => {
      let der = body()?;
      check_rsa_bits(pkcs1_bits(&der).ok())?;
      check_der_size(&der)?;
      false
    }
    ("RSA PRIVATE KEY", Some(cipher)) if cipher.starts_with(DEK_AES_128_CBC) => {
      check_der_size(&body()?)?;
      true
    }
    ("RSA PRIVATE KEY" | "EC PRIVATE KEY", Some(_)) => return Err(unsupported_encryption()),
    _ => return Err(unreadable("its format is not one of OpenSSH, PKCS#8, PKCS#1, SEC1 and PPK")),
  };
  Ok(Envelope { text: block, encrypted })
}

/// The bits of the modulus of a PKCS#1 key (RFC 8017, A.1.2), which is all
/// of it that is looked at.
fn pkcs1_bits(der: &[u8]) -> der::Result<usize> {
  let mut reader = SliceReader::new(der)?;
  let _sequence = Header::decode(&mut reader)?;
  let _version = u8::decode(&mut reader)?;
  let modulus = UintRef::decode(&mut reader)?.as_bytes();
  let unused = modulus.first().map_or(0, |byte| byte.leading_zeros() as usize);
  Ok(modulus.len() * 8 - unused)
}

/// Bounds the numbers of a DER key that cannot be seen: the modulus of an
/// encrypted one, and the others of every RSA key.
fn check_der_size(der: &[u8]) -> Result<(), SshError> {
  if der.len() > DER_MAX_BYTES {
    return Err(unreadable(format!(
      "it is larger than an RSA key of {SSH_RSA_MAX_BITS} bits, the most that is allowed"
    )));
  }
  Ok(())
}

/// The first private key block of `text`, with its label. Each line is
/// trimmed, so an indented key in a source file reads.
fn pem_block(text: &str) -> Result<(String, Zeroizing<String>), SshError> {
  let label_of = |line: &str| {
    let label = line.strip_prefix(PEM_BEGIN)?.strip_suffix(PEM_TAIL)?;
    label.ends_with("PRIVATE KEY").then(|| label.to_string())
  };
  let mut lines = text.lines().map(str::trim);
  let Some(label) = lines.find_map(label_of) else {
    return Err(unreadable("the text holds none"));
  };
  let mut block = Zeroizing::new(String::with_capacity(text.len() + PEM_BEGIN.len()));
  block.push_str(&format!("{PEM_BEGIN}{label}{PEM_TAIL}\n"));
  for line in lines {
    if line.starts_with(PEM_BEGIN) {
      // The decoder would take this one's label for the whole.
      break;
    }
    block.push_str(line);
    block.push('\n');
    if line.starts_with(PEM_END) {
      return Ok((label, block));
    }
  }
  Err(unreadable("it is cut off: it has no END line"))
}

fn openssh_encrypted(bytes: &[u8]) -> Result<bool, SshError> {
  let key = PrivateKey::from_bytes(bytes).map_err(|error| match error {
    ssh_key::Error::AlgorithmUnknown | ssh_key::Error::AlgorithmUnsupported { .. } => {
      unreadable("its key type or its encryption is not supported")
    }
    _ => unreadable("it does not read"),
  })?;
  check_rsa_bits(rsa_bits(key.public_key()))?;
  if let Kdf::Bcrypt { rounds, .. } = key.kdf() {
    if *rounds > SSH_BCRYPT_MAX_ROUNDS {
      return Err(too_costly("bcrypt rounds", (*rounds).into(), SSH_BCRYPT_MAX_ROUNDS.into()));
    }
  }
  Ok(key.is_encrypted())
}

fn check_pkcs8_encryption(der: &[u8]) -> Result<(), SshError> {
  // PBES1 (the older openssl) does not read, and neither does PBES2 with a
  // cipher that pkcs5 does not know.
  let info = EncryptedPrivateKeyInfoRef::from_der(der).map_err(|_| unsupported_encryption())?;
  let Some(scheme) = info.encryption_algorithm.pbes2() else {
    return Err(unsupported_encryption());
  };
  match &scheme.kdf {
    Pbes2Kdf::Pbkdf2(params) => {
      if params.iteration_count > SSH_PBKDF2_MAX_ITERATIONS {
        let max = SSH_PBKDF2_MAX_ITERATIONS;
        return Err(too_costly("PBKDF2 iterations", params.iteration_count.into(), max.into()));
      }
      // The digests RustCrypto's pkcs5 keeps for reading old data only are
      // not built in.
      match params.prf {
        pkcs8::pkcs5::pbes2::Pbkdf2Prf::HmacWithSha1 => Err(unsupported_encryption()),
        _ => Ok(()),
      }
    }
    Pbes2Kdf::Scrypt(params) => {
      // RFC 7914: 128 * N * r bytes.
      let memory = u64::from(params.block_size).saturating_mul(params.cost_parameter).saturating_mul(128);
      check_memory(memory)?;
      check_parallelism(params.parallelization.into())
    }
    _ => Err(unsupported_encryption()),
  }
}

fn check_memory(bytes: u64) -> Result<(), SshError> {
  if bytes > SSH_KDF_MAX_MEMORY_BYTES {
    return Err(too_costly("bytes of memory", bytes, SSH_KDF_MAX_MEMORY_BYTES));
  }
  Ok(())
}

fn check_parallelism(lanes: u64) -> Result<(), SshError> {
  if lanes > SSH_KDF_MAX_PARALLELISM.into() {
    return Err(too_costly("lanes", lanes, SSH_KDF_MAX_PARALLELISM.into()));
  }
  Ok(())
}

fn ppk_envelope(text: &str) -> Result<Envelope, SshError> {
  // The last line of a name counts, as for the decoder: a small cost ahead
  // of a large one is no way past the bound.
  let header = |name: &str| {
    text.lines().filter_map(|line| line.strip_prefix(name)?.strip_prefix(": ")).next_back().unwrap_or_default()
  };
  let encrypted = match header("Encryption") {
    "none" => false,
    "aes256-cbc" => true,
    _ => return Err(unsupported_encryption()),
  };
  if encrypted && !text.starts_with(PPK_VERSION_2) {
    let number = |name: &str| {
      header(name).parse::<u64>().map_err(|_| unreadable(format!("its {name} line does not hold a number")))
    };
    // In KiB.
    let memory = number("Argon2-Memory")?.saturating_mul(1024);
    check_memory(memory)?;
    let passes = number("Argon2-Passes")?;
    if passes > SSH_ARGON2_MAX_PASSES.into() {
      return Err(too_costly("Argon2 passes", passes, SSH_ARGON2_MAX_PASSES.into()));
    }
    let work = memory.saturating_mul(passes);
    if work > SSH_ARGON2_MAX_WORK_BYTES {
      return Err(too_costly("bytes of memory over all Argon2 passes", work, SSH_ARGON2_MAX_WORK_BYTES));
    }
    check_parallelism(number("Argon2-Parallelism")?)?;
  }
  Ok(Envelope { text: Zeroizing::new(text.to_string()), encrypted })
}
