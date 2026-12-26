use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use pkcs8::der::{Decode, Encode};
use pkcs8::pkcs5::pbes2::{Kdf, Parameters};
use pkcs8::pkcs5::EncryptionScheme;
use pkcs8::EncryptedPrivateKeyInfoRef;

use crate::ssh::{
  generate_key, parse_private_key, HostKeyPin, KeyInfo, KeyProblem, KeyType, SshError, SshErrorCode,
  SSH_ARGON2_MAX_PASSES, SSH_BCRYPT_MAX_ROUNDS, SSH_KDF_MAX_MEMORY_BYTES, SSH_KDF_MAX_PARALLELISM,
  SSH_KEY_TEXT_MAX_BYTES, SSH_PBKDF2_MAX_ITERATIONS,
};

macro_rules! key {
  ($name:literal) => {
    include_str!(concat!("../data/ssh/", $name))
  };
}

const PASSPHRASE: &str = "right";
const PPK_PASSPHRASE: &str = "123";
const WRONG: &str = "a wrong passphrase";

const ED25519: &str = "SHA256:FbunwvIL0uK7KHE5YwoQaYbjO1YLqDu581hymTIT0CY";
const ED25519_PKCS8: &str = "SHA256:VFs9+uFRcp/Th/ur56GdL5qcw+5xKJhmkJXhmVQmkXI";
const ECDSA: &str = "SHA256:X2v4QKld7bSxkPZ3cweb6yN+52vDjgEYSeSmCInY+6M";
const RSA: &str = "SHA256:gucH1Uu+4GYHfvx3IDDPBROlrloO6KJV9252zMa/MeI";

fn parse(text: &str, passphrase: Option<&str>) -> Result<KeyInfo, SshError> {
  let runtime = tokio::runtime::Builder::new_current_thread().build().expect("a runtime");
  runtime.block_on(parse_private_key(text.to_string(), passphrase.map(str::to_string)))
}

/// `text` does not read, for `problem`, and the message holds nothing of it.
#[track_caller]
fn refused(text: &str, passphrase: Option<&str>, problem: KeyProblem) -> String {
  let error = parse(text, passphrase).expect_err("the key must not read");
  assert_eq!((error.code, error.key_problem), (SshErrorCode::Key, Some(problem)), "{error}");
  assert!(!passphrase.is_some_and(|passphrase| format!("{error:?}").contains(passphrase)), "{error:?}");
  for line in text.lines().filter(|line| line.len() > 20 && !line.contains(' ')) {
    assert!(!error.message.contains(line), "{error}");
  }
  error.message
}

#[test]
fn every_plain_format_reads() {
  for (text, key_type, fingerprint) in [
    (key!("ed25519"), "ssh-ed25519", ED25519),
    (key!("ed25519_pkcs8"), "ssh-ed25519", ED25519_PKCS8),
    (key!("ecdsa_pkcs8"), "ecdsa-sha2-nistp256", ECDSA),
    (key!("ecdsa_sec1"), "ecdsa-sha2-nistp256", ECDSA),
    (key!("rsa_pkcs1"), "ssh-rsa", RSA),
  ] {
    let info = parse(text, None).expect("a plain key");
    assert_eq!((info.key_type.as_str(), info.fingerprint.as_str()), (key_type, fingerprint));
    assert!(info.public_key.starts_with(&format!("{key_type} AAAA")), "{}", info.public_key);
    // A passphrase for a key without one is not used.
    assert_eq!(parse(text, Some(WRONG)), Ok(info));
  }
  let ppk = parse(key!("ed25519_ppk3"), None).expect("a plain PPK key");
  assert_eq!(parse(key!("ed25519_ppk3"), Some(WRONG)), Ok(ppk));
}

#[test]
fn every_encrypted_format_reads_with_its_passphrase() {
  for (text, passphrase, fingerprint) in [
    (key!("ed25519_enc"), PASSPHRASE, Some(ED25519)),
    (key!("ecdsa_pkcs8_pbkdf2"), PASSPHRASE, Some(ECDSA)),
    (key!("ecdsa_pkcs8_scrypt"), PASSPHRASE, Some(ECDSA)),
    (key!("rsa_pkcs1_enc"), PASSPHRASE, Some(RSA)),
    (key!("ed25519_ppk3_enc"), PPK_PASSPHRASE, None),
    (key!("rsa_ppk2_enc"), PPK_PASSPHRASE, None),
  ] {
    refused(text, None, KeyProblem::Encrypted);
    refused(text, Some(WRONG), KeyProblem::Passphrase);
    let info = parse(text, Some(passphrase)).expect("the right passphrase");
    assert!(fingerprint.is_none_or(|fingerprint| info.fingerprint == fingerprint), "{info:?}");
  }
}

#[test]
fn an_encryption_that_is_not_read_names_the_way_out() {
  for text in [key!("rsa_pkcs1_aes256"), key!("ecdsa_sec1_enc"), key!("ecdsa_pkcs8_sha1"), key!("ecdsa_pkcs8_pbes1")] {
    for passphrase in [None, Some(PASSPHRASE)] {
      let message = refused(text, passphrase, KeyProblem::Format);
      assert!(message.contains("ssh-keygen -p"), "{message}");
    }
  }
}

#[test]
fn a_text_that_is_no_key_is_refused() {
  let whole = key!("ed25519");
  for text in ["", "not a key", ED25519, &whole[..whole.len() / 2], &whole.replace("b3BlbnNz", "AAAAAAAA")] {
    refused(text, None, KeyProblem::Format);
  }
  // DSA.
  refused(key!("dsa_ppk3"), None, KeyProblem::Format);
  let long = format!("{whole}{}", " ".repeat(SSH_KEY_TEXT_MAX_BYTES));
  refused(&long, None, KeyProblem::Format);
}

#[test]
fn a_key_reads_with_text_around_it_and_with_other_line_ends() {
  let key = key!("ed25519");
  let indented: String = key.lines().map(|line| format!("    {line}\r\n")).collect();
  let info = parse(&format!("Bag Attributes\n{indented}\nmore"), None).expect("an indented key");
  assert_eq!(info.fingerprint, ED25519);
  assert!(info.public_key.ends_with(" test key"), "{}", info.public_key);
}

/// The OpenSSH key with `rounds` of bcrypt in its header.
fn openssh_with_rounds(rounds: u32) -> String {
  const KDF: &[u8] = b"bcrypt";
  /// After the name: the length of the options, the salt with its length.
  const TO_ROUNDS: usize = KDF.len() + 4 + 4 + 16;
  let body: String = key!("ed25519_enc").lines().filter(|line| !line.starts_with('-')).collect();
  let mut bytes = STANDARD.decode(body).expect("base64");
  let kdf = bytes.windows(KDF.len()).position(|name| name == KDF).expect("the KDF's name");
  bytes[kdf + TO_ROUNDS..kdf + TO_ROUNDS + 4].copy_from_slice(&rounds.to_be_bytes());
  format!("-----BEGIN OPENSSH PRIVATE KEY-----\n{}\n-----END OPENSSH PRIVATE KEY-----\n", STANDARD.encode(bytes))
}

/// `text`, an encrypted PKCS#8 key, with the costs `change` gives it.
fn pkcs8_with(text: &str, change: impl FnOnce(&mut Kdf)) -> String {
  let body: String = text.lines().filter(|line| !line.starts_with('-')).collect();
  let der = STANDARD.decode(body).expect("base64");
  let info = EncryptedPrivateKeyInfoRef::from_der(&der).expect("an encrypted key");
  let mut parameters: Parameters = info.encryption_algorithm.pbes2().expect("PBES2").clone();
  change(&mut parameters.kdf);
  let changed = EncryptedPrivateKeyInfoRef {
    encryption_algorithm: EncryptionScheme::from(parameters),
    encrypted_data: info.encrypted_data,
  };
  let der = changed.to_der().expect("DER");
  format!("-----BEGIN ENCRYPTED PRIVATE KEY-----\n{}\n-----END ENCRYPTED PRIVATE KEY-----\n", STANDARD.encode(der))
}

fn pbkdf2_with(iterations: u32) -> String {
  pkcs8_with(key!("ecdsa_pkcs8_pbkdf2"), |kdf| {
    let Kdf::Pbkdf2(params) = kdf else { panic!("not PBKDF2") };
    params.iteration_count = iterations;
  })
}

fn scrypt_with(n: u64, r: u16, p: u16) -> String {
  pkcs8_with(key!("ecdsa_pkcs8_scrypt"), |kdf| {
    let Kdf::Scrypt(params) = kdf else { panic!("not scrypt") };
    (params.cost_parameter, params.block_size, params.parallelization) = (n, r, p);
  })
}

fn ppk_with(name: &str, value: u64) -> String {
  let line = |text: &str| if text.starts_with(name) { format!("{name}: {value}\n") } else { format!("{text}\n") };
  key!("ed25519_ppk3_enc").lines().map(line).collect()
}

/// Each cost is refused with its number, whether or not there is a
/// passphrase, and before any of it is spent.
#[test]
fn a_passphrase_that_costs_too_much_is_not_tried() {
  let rounds = SSH_BCRYPT_MAX_ROUNDS + 1;
  let iterations = SSH_PBKDF2_MAX_ITERATIONS + 1;
  let kib = SSH_KDF_MAX_MEMORY_BYTES / 1024 + 1;
  let passes = u64::from(SSH_ARGON2_MAX_PASSES) + 1;
  let lanes = SSH_KDF_MAX_PARALLELISM + 1;
  // N * r * 128 bytes: twice the bound.
  let n = SSH_KDF_MAX_MEMORY_BYTES * 2 / 128 / 8;
  let ppk = key!("ed25519_ppk3_enc");
  let memory = ppk_with("Argon2-Memory", u32::MAX.into());
  for (text, cost) in [
    (openssh_with_rounds(rounds), rounds.to_string()),
    (pbkdf2_with(iterations), iterations.to_string()),
    (scrypt_with(n, 8, 1), (SSH_KDF_MAX_MEMORY_BYTES * 2).to_string()),
    (scrypt_with(u64::MAX, u16::MAX, 1), u64::MAX.to_string()),
    (scrypt_with(2, 1, lanes as u16), lanes.to_string()),
    (ppk_with("Argon2-Memory", kib), (kib * 1024).to_string()),
    (ppk_with("Argon2-Passes", passes), passes.to_string()),
    (ppk_with("Argon2-Parallelism", lanes.into()), lanes.to_string()),
    // A small cost ahead of the large one, and the version written another
    // way: the decoder takes the last line, and `03` as 3.
    (memory.replace("Argon2-Memory", "Argon2-Memory: 8\nArgon2-Memory"), (u64::from(u32::MAX) * 1024).to_string()),
    (memory.replace("File-3", "File-03"), (u64::from(u32::MAX) * 1024).to_string()),
  ] {
    for passphrase in [None, Some(PASSPHRASE)] {
      let message = refused(&text, passphrase, KeyProblem::Format);
      assert!(message.contains(&cost), "{message} does not name {cost}");
    }
  }
  // The patched texts are refused for their cost alone.
  assert!(parse(&openssh_with_rounds(1), Some(PASSPHRASE)).is_ok());
  assert!(parse(&pbkdf2_with(2), Some(PASSPHRASE)).is_ok());
  assert!(parse(&scrypt_with(2, 1, 1), Some(PASSPHRASE)).is_ok());
  assert_eq!(ppk_with("Argon2-Memory", 8192), ppk.replace("\r\n", "\n"));
}

#[test]
fn a_generated_key_reads_back() {
  for (name, key_type) in [("ssh-ed25519", KeyType::Ed25519), ("ecdsa-sha2-nistp256", KeyType::EcdsaP256)] {
    assert_eq!(KeyType::parse(name), Ok(key_type));
    let key = generate_key(key_type, "a test").expect("a key");
    assert_eq!(key.info.key_type, name);
    assert!(key.info.public_key.starts_with(&format!("{name} ")) && key.info.public_key.ends_with(" a test"));
    assert!(key.private_key.starts_with("-----BEGIN OPENSSH PRIVATE KEY-----\n"));
    assert!(!format!("{key:?}").contains("PRIVATE"), "{key:?}");
    assert_eq!(parse(&key.private_key, None).as_ref(), Ok(&key.info));
    assert!(HostKeyPin::new(&key.info.fingerprint, Some(name)).is_ok());
  }
  assert!(!generate_key(KeyType::Ed25519, "").expect("a key").info.public_key.ends_with(' '));
}

#[test]
fn a_wrong_option_is_refused() {
  assert!(KeyType::parse("ssh-rsa").is_err());
  assert!(generate_key(KeyType::Ed25519, "a\nssh-ed25519 AAAA").is_err());
  assert!(HostKeyPin::new(ED25519, None).is_ok());
  for fingerprint in ["", "SHA256:", &ED25519[7..], &ED25519[..49], &format!("{ED25519}="), "MD5:aa:bb"] {
    assert!(HostKeyPin::new(fingerprint, None).is_err(), "{fingerprint}");
  }
  for key_type in ["rsa-sha2-512", "ssh-dss", ""] {
    assert!(HostKeyPin::new(ED25519, Some(key_type)).is_err(), "{key_type}");
  }
}
