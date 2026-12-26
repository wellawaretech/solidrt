//! Which algorithms a connection offers.
//!
//! The lists are forge's own, never russh's defaults, which hold the SHA-1
//! `ssh-rsa`. An older name works only when the app lists it.
//!
//! russh keeps strict key exchange (the fix for the Terrapin attack) and the
//! `ext-info-c` marker as entries of the key exchange list, so a list
//! without them turns both off without a word. They are added to every list
//! here, and a list that names them is refused.

use std::borrow::Cow;

use russh::keys::Algorithm;
use russh::{cipher, compression, kex, mac, Names, Preferred};

use super::keys::HostKeyPin;
use crate::value::Value;

/// Every key exchange a list may name, in OpenSSH's order of preference; the
/// SHA-1 ones come last.
const KEX: [&str; 15] = [
  "mlkem768x25519-sha256",
  "curve25519-sha256",
  "curve25519-sha256@libssh.org",
  "ecdh-sha2-nistp256",
  "ecdh-sha2-nistp384",
  "ecdh-sha2-nistp521",
  "diffie-hellman-group-exchange-sha256",
  "diffie-hellman-group16-sha512",
  "diffie-hellman-group18-sha512",
  "diffie-hellman-group17-sha512",
  "diffie-hellman-group15-sha512",
  "diffie-hellman-group14-sha256",
  "diffie-hellman-group-exchange-sha1",
  "diffie-hellman-group14-sha1",
  "diffie-hellman-group1-sha1",
];
const KEX_DEFAULT: [&str; 3] = ["mlkem768x25519-sha256", "curve25519-sha256", "ecdh-sha2-nistp256"];

const HOST_KEYS: [&str; 7] = [
  "ssh-ed25519",
  "ecdsa-sha2-nistp256",
  "ecdsa-sha2-nistp384",
  "ecdsa-sha2-nistp521",
  "rsa-sha2-512",
  "rsa-sha2-256",
  SSH_RSA,
];
/// All but the last: `ssh-rsa` signs with SHA-1.
const HOST_KEYS_DEFAULT: usize = 6;

const CIPHERS: [&str; 6] = [
  "chacha20-poly1305@openssh.com",
  "aes128-gcm@openssh.com",
  "aes256-gcm@openssh.com",
  "aes128-ctr",
  "aes192-ctr",
  "aes256-ctr",
];

const MACS: [&str; 6] = [
  "hmac-sha2-256-etm@openssh.com",
  "hmac-sha2-512-etm@openssh.com",
  "hmac-sha2-256",
  "hmac-sha2-512",
  "hmac-sha1-etm@openssh.com",
  "hmac-sha1",
];
/// The SHA-2 ones.
const MACS_DEFAULT: usize = 4;

/// Two things with one name (RFC 4253, 6.6): the format of every RSA key,
/// and the SHA-1 signature with one.
pub(crate) const SSH_RSA: &str = "ssh-rsa";

/// The entries of the key exchange list that are no key exchange.
const KEX_MARKERS: [kex::Name; 2] = [kex::EXTENSION_SUPPORT_AS_CLIENT, kex::EXTENSION_OPENSSH_STRICT_KEX_AS_CLIENT];

/// Algorithm names by class, the preferred one first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AlgorithmLists {
  pub kex: Vec<String>,
  pub host_keys: Vec<String>,
  pub ciphers: Vec<String>,
  pub macs: Vec<String>,
}

/// The lists an app gives; a class without one has its default.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AlgorithmChoice {
  pub kex: Option<Vec<String>>,
  pub host_keys: Option<Vec<String>>,
  pub ciphers: Option<Vec<String>>,
  pub macs: Option<Vec<String>>,
}

fn names(list: &[&str]) -> Vec<String> {
  list.iter().map(|name| name.to_string()).collect()
}

/// `{ kex, hostKeys, ciphers, macs }`.
impl From<AlgorithmLists> for Value {
  fn from(lists: AlgorithmLists) -> Value {
    Value::map(
      [("kex", lists.kex), ("hostKeys", lists.host_keys), ("ciphers", lists.ciphers), ("macs", lists.macs)]
        .map(|(name, list)| (name, Value::list(list))),
    )
  }
}

/// What a connection offers without a choice: modern algorithms only.
pub fn default_algorithms() -> AlgorithmLists {
  AlgorithmLists {
    kex: names(&KEX_DEFAULT),
    host_keys: names(&HOST_KEYS[..HOST_KEYS_DEFAULT]),
    ciphers: names(&CIPHERS),
    macs: names(&MACS[..MACS_DEFAULT]),
  }
}

/// Every name an `AlgorithmChoice` may hold.
pub fn supported_algorithms() -> AlgorithmLists {
  AlgorithmLists { kex: names(&KEX), host_keys: names(&HOST_KEYS), ciphers: names(&CIPHERS), macs: names(&MACS) }
}

/// The key format behind a host key algorithm: an RSA key is `ssh-rsa`
/// whatever hash signs with it.
pub(crate) fn key_type_of(algorithm: &str) -> &str {
  if algorithm.starts_with("rsa-sha2-") {
    SSH_RSA
  } else {
    algorithm
  }
}

/// The lists of one connection, checked.
#[derive(Clone, Debug)]
pub(crate) struct Algorithms {
  lists: AlgorithmLists,
  takes_ssh_rsa: bool,
  /// The key types of the pins, when each pin has one: no other is offered.
  pinned_types: Option<Vec<String>>,
}

impl Algorithms {
  /// `choice` over the defaults. With `pins` that all have a type, only host
  /// keys of those types are offered. Fails on an unknown name, an empty
  /// list, and when nothing is left to offer.
  pub(crate) fn new(choice: AlgorithmChoice, pins: &[HostKeyPin]) -> Result<Algorithms, String> {
    let supported = supported_algorithms();
    let defaults = default_algorithms();
    if let Some(marker) =
      choice.kex.iter().flatten().find(|name| KEX_MARKERS.iter().any(|m| m.as_ref() == name.as_str()))
    {
      return Err(format!("algorithms.kex: '{marker}' is always on, leave it out"));
    }
    let mut lists = AlgorithmLists {
      kex: pick("kex", choice.kex, defaults.kex, &supported.kex)?,
      host_keys: pick("hostKeys", choice.host_keys, defaults.host_keys, &supported.host_keys)?,
      ciphers: pick("ciphers", choice.ciphers, defaults.ciphers, &supported.ciphers)?,
      macs: pick("macs", choice.macs, defaults.macs, &supported.macs)?,
    };
    // Before the pins narrow the list: a pin says which key the server has,
    // and nothing about the user's own.
    let takes_ssh_rsa = lists.host_keys.iter().any(|name| name == SSH_RSA);
    let pinned_types = pinned_types(pins);
    if let Some(types) = &pinned_types {
      lists.host_keys.retain(|name| types.iter().any(|pinned| pinned == key_type_of(name)));
      if lists.host_keys.is_empty() {
        return Err(format!("algorithms.hostKeys has no algorithm for a pinned key ({})", types.join(", ")));
      }
    }
    Ok(Algorithms { lists, takes_ssh_rsa, pinned_types })
  }

  /// Whether a user key may sign with SHA-1: only when the app named
  /// `ssh-rsa`.
  pub(crate) fn takes_ssh_rsa(&self) -> bool {
    self.takes_ssh_rsa
  }

  /// The only key types that are offered, `None` without pins that narrow
  /// them.
  pub(crate) fn pinned_types(&self) -> Option<&[String]> {
    self.pinned_types.as_deref()
  }

  #[cfg(test)]
  pub(crate) fn lists(&self) -> &AlgorithmLists {
    &self.lists
  }

  /// The lists as russh takes them. Fails only on a name russh does not
  /// know, which `supported_algorithms` holds none of.
  pub(crate) fn preferred(&self) -> Result<Preferred, String> {
    fn all<T>(names: &[String], read: impl Fn(&str) -> Option<T>) -> Result<Vec<T>, String> {
      names.iter().map(|name| read(name).ok_or_else(|| format!("Unknown algorithm '{name}'"))).collect()
    }
    let mut kex = all(&self.lists.kex, |name| kex::Name::try_from(name).ok())?;
    kex.extend(KEX_MARKERS);
    Ok(Preferred {
      kex: Cow::Owned(kex),
      key: Cow::Owned(all(&self.lists.host_keys, |name| Algorithm::new(name).ok())?),
      host_key_certificates: Cow::Borrowed(&[]),
      cipher: Cow::Owned(all(&self.lists.ciphers, |name| cipher::Name::try_from(name).ok())?),
      mac: Cow::Owned(all(&self.lists.macs, |name| mac::Name::try_from(name).ok())?),
      compression: Cow::Borrowed(&[compression::NONE]),
    })
  }
}

/// The types of `pins` when each of them has one; one pin without a type can
/// be a key of any.
fn pinned_types(pins: &[HostKeyPin]) -> Option<Vec<String>> {
  if pins.is_empty() {
    return None;
  }
  pins.iter().map(|pin| pin.key_type().map(str::to_string)).collect()
}

fn pick(
  class: &str,
  chosen: Option<Vec<String>>,
  default: Vec<String>,
  supported: &[String],
) -> Result<Vec<String>, String> {
  let Some(chosen) = chosen else {
    return Ok(default);
  };
  if chosen.is_empty() {
    return Err(format!("algorithms.{class} is empty"));
  }
  match chosen.iter().find(|name| !supported.contains(name)) {
    Some(unknown) => {
      Err(format!("algorithms.{class}: unknown algorithm '{unknown}' (supported: {})", supported.join(", ")))
    }
    None => Ok(chosen),
  }
}

/// The algorithms two sides agreed on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NegotiatedAlgorithms {
  pub kex: String,
  pub host_key: String,
  /// From the server, and to it.
  pub cipher_in: String,
  pub cipher_out: String,
  /// `None`: the cipher authenticates what it encrypts.
  pub mac_in: Option<String>,
  pub mac_out: Option<String>,
  /// `false`: the server does not have the Terrapin fix.
  pub strict_kex: bool,
}

/// `{ kex, hostKey, cipherIn, cipherOut, macIn, macOut, strictKex }`.
impl From<NegotiatedAlgorithms> for Value {
  fn from(names: NegotiatedAlgorithms) -> Value {
    Value::map([
      ("kex", Value::from(names.kex)),
      ("hostKey", Value::from(names.host_key)),
      ("cipherIn", Value::from(names.cipher_in)),
      ("cipherOut", Value::from(names.cipher_out)),
      ("macIn", Value::from(names.mac_in)),
      ("macOut", Value::from(names.mac_out)),
      ("strictKex", Value::from(names.strict_kex)),
    ])
  }
}

impl NegotiatedAlgorithms {
  pub(crate) fn from_russh(names: &Names) -> NegotiatedAlgorithms {
    // russh names the MAC the lists would give for an authenticating cipher
    // too, where none is used.
    let mac = |cipher: &cipher::Name, mac: &mac::Name| {
      let authenticates = cipher.as_ref().contains("-gcm@") || cipher.as_ref().contains("-poly1305@");
      (!authenticates).then(|| mac.as_ref().to_string())
    };
    NegotiatedAlgorithms {
      kex: names.kex.as_ref().to_string(),
      host_key: names.key.as_str().to_string(),
      cipher_in: names.server_cipher.as_ref().to_string(),
      cipher_out: names.client_cipher.as_ref().to_string(),
      mac_in: mac(&names.server_cipher, &names.server_mac),
      mac_out: mac(&names.client_cipher, &names.client_mac),
      strict_kex: names.strict_kex(),
    }
  }
}
