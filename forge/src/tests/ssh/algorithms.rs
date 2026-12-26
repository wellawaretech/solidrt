use russh::{cipher, kex, mac, Preferred};

use crate::ssh::algorithms::Algorithms;
use crate::ssh::{default_algorithms, supported_algorithms, AlgorithmChoice, HostKeyPin};

/// The names of russh's tables that offer no protection.
const NOTHING: [&str; 2] = ["none", "clear"];

fn sorted<'a>(names: impl Iterator<Item = &'a str>) -> Vec<String> {
  let mut names: Vec<String> = names.filter(|name| !NOTHING.contains(name)).map(str::to_string).collect();
  names.sort();
  names
}

fn list(names: &[&str]) -> Option<Vec<String>> {
  Some(names.iter().map(|name| name.to_string()).collect())
}

fn pin(key_type: Option<&str>) -> HostKeyPin {
  HostKeyPin::new("SHA256:47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU", key_type).expect("a pin")
}

fn names<T: AsRef<str>>(list: &[T]) -> Vec<String> {
  list.iter().map(|name| name.as_ref().to_string()).collect()
}

fn preferred(choice: AlgorithmChoice) -> Preferred {
  Algorithms::new(choice, &[]).expect("a valid choice").preferred().expect("names russh knows")
}

#[test]
fn the_supported_names_are_what_russh_has() {
  let supported = supported_algorithms();
  let ours = |names: &[String]| sorted(names.iter().map(String::as_str));
  assert_eq!(ours(&supported.kex), sorted(kex::ALL_KEX_ALGORITHMS.iter().map(|name| name.as_ref())));
  assert_eq!(ours(&supported.ciphers), sorted(cipher::ALL_CIPHERS.iter().map(|name| name.as_ref())));
  assert_eq!(ours(&supported.macs), sorted(mac::ALL_MAC_ALGORITHMS.iter().map(|name| name.as_ref())));
  let all = AlgorithmChoice {
    kex: Some(supported.kex),
    host_keys: Some(supported.host_keys.clone()),
    ciphers: Some(supported.ciphers),
    macs: Some(supported.macs),
  };
  assert_eq!(preferred(all).key.iter().map(|key| key.to_string()).collect::<Vec<_>>(), supported.host_keys);
}

#[test]
fn the_defaults_hold_no_sha1() {
  let defaults = default_algorithms();
  for name in [&defaults.kex, &defaults.host_keys, &defaults.ciphers, &defaults.macs].into_iter().flatten() {
    assert!(!name.contains("sha1") && name != "ssh-rsa", "{name} is a default");
  }
  assert!(!Algorithms::new(AlgorithmChoice::default(), &[]).expect("the defaults").takes_ssh_rsa());
}

#[test]
fn strict_kex_and_ext_info_stay_on_with_a_list_of_the_app() {
  for choice in
    [AlgorithmChoice::default(), AlgorithmChoice { kex: list(&["ecdh-sha2-nistp384"]), ..Default::default() }]
  {
    let kex = names(&preferred(choice).kex);
    assert_eq!(kex[kex.len() - 2..], ["ext-info-c", "kex-strict-c-v00@openssh.com"]);
  }
}

#[test]
fn a_list_replaces_the_default_of_its_class_only() {
  let preferred =
    preferred(AlgorithmChoice { macs: list(&["hmac-sha1"]), host_keys: list(&["ssh-rsa"]), ..Default::default() });
  assert_eq!(names(&preferred.mac), ["hmac-sha1"]);
  assert_eq!(names(&preferred.key), ["ssh-rsa"]);
  assert_eq!(names(&preferred.cipher), default_algorithms().ciphers);
  assert_eq!(names(&preferred.compression), ["none"]);
  assert!(preferred.host_key_certificates.is_empty());
}

#[test]
fn an_unknown_name_an_empty_list_and_a_marker_are_refused() {
  let refused = |choice: AlgorithmChoice, text: &str| {
    let error = Algorithms::new(choice, &[]).expect_err("refused");
    assert!(error.contains(text), "{error}");
  };
  refused(AlgorithmChoice { kex: list(&["curve25519-sha256", "nope"]), ..Default::default() }, "kex: unknown");
  refused(AlgorithmChoice { ciphers: list(&["none"]), ..Default::default() }, "ciphers: unknown");
  refused(AlgorithmChoice { macs: list(&[]), ..Default::default() }, "macs is empty");
  refused(AlgorithmChoice { kex: list(&["kex-strict-c-v00@openssh.com"]), ..Default::default() }, "always on");
  refused(AlgorithmChoice { kex: list(&["ext-info-c"]), ..Default::default() }, "always on");
}

#[test]
fn typed_pins_narrow_the_host_keys() {
  let offered = |choice: AlgorithmChoice, pins: &[HostKeyPin]| {
    Algorithms::new(choice, pins).map(|algorithms| algorithms.lists().host_keys.clone())
  };
  let rsa = pin(Some("ssh-rsa"));
  let ed25519 = pin(Some("ssh-ed25519"));
  assert_eq!(
    offered(Default::default(), std::slice::from_ref(&ed25519)).as_deref(),
    Ok(&["ssh-ed25519".to_string()][..])
  );
  // An RSA key signs with SHA-2, whatever its format is called.
  assert_eq!(
    offered(Default::default(), std::slice::from_ref(&rsa)),
    Ok(list(&["rsa-sha2-512", "rsa-sha2-256"]).unwrap_or_default())
  );
  assert_eq!(offered(Default::default(), &[rsa.clone(), ed25519.clone()]).map(|names| names.len()), Ok(3));
  // One pin without a type can be a key of any.
  assert_eq!(offered(Default::default(), &[rsa.clone(), pin(None)]), Ok(default_algorithms().host_keys));
  // With a list of the app, what both hold.
  let old = AlgorithmChoice { host_keys: list(&["ssh-rsa", "ssh-ed25519"]), ..Default::default() };
  assert_eq!(offered(old.clone(), &[rsa]), Ok(vec!["ssh-rsa".to_string()]));
  assert!(offered(old.clone(), &[pin(Some("ecdsa-sha2-nistp256"))]).is_err());
  // The opt-in is for the user's key too, which the pins say nothing about.
  let narrowed = Algorithms::new(old, &[ed25519]).expect("a valid choice");
  assert_eq!(narrowed.lists().host_keys, ["ssh-ed25519"]);
  assert!(narrowed.takes_ssh_rsa());
}
