use russh::keys::ssh_key::public::{KeyData, RsaPublicKey};
use russh::keys::ssh_key::Mpint;
use russh::keys::{decode_secret_key, PublicKey};

use crate::ssh::hello::host_key_bits;

const PADDING_BYTES: u8 = 5;

fn string(bytes: &[u8]) -> Vec<u8> {
  [&(bytes.len() as u32).to_be_bytes()[..], bytes].concat()
}

fn packet(payload: &[u8]) -> Vec<u8> {
  string(&[&[PADDING_BYTES], payload, &[0; PADDING_BYTES as usize]].concat())
}

fn rsa(bits: usize) -> Vec<u8> {
  let modulus = Mpint::from_bytes(&vec![0xff; bits / 8]).expect("a modulus");
  let exponent = Mpint::from_bytes(&[1, 0, 1]).expect("an exponent");
  let key = RsaPublicKey::new(exponent, modulus).expect("a key");
  PublicKey::new(KeyData::Rsa(key), "").to_bytes().expect("the key encodes")
}

/// The answer of a key exchange with `key`, and the fields after it.
fn reply(kind: u8, key: &[u8]) -> Vec<u8> {
  packet(&[&[kind], &string(key)[..], &string(b"a point"), &string(b"a signature")].concat())
}

#[test]
fn the_size_of_an_rsa_host_key_is_found() {
  let version = b"SSH-2.0-old\r\n".to_vec();
  let ed25519 = decode_secret_key(include_str!("../data/ssh/ed25519"), None).expect("a key");
  let ed25519 = ed25519.public_key().to_bytes().expect("the key encodes");
  let lists = packet(&[20; 40]);
  for (parts, bits) in [
    (vec![version.clone(), lists.clone(), reply(31, &rsa(4096))], Some(4096)),
    (vec![b"Hello\r\n\r\nto you\n".to_vec(), version.clone(), lists.clone(), reply(31, &rsa(16384))], Some(16384)),
    // A group exchange: the group comes first, under the number of the
    // other exchange's answer.
    (
      vec![version.clone(), packet(&[&[31][..], &string(&[0x7f; 256]), &string(&[2])].concat()), reply(33, &rsa(8200))],
      Some(8200),
    ),
    (vec![version.clone(), lists.clone(), reply(31, &ed25519)], None),
    (vec![version.clone(), lists.clone()], None),
    (vec![lists.clone(), reply(31, &rsa(4096))], None),
  ] {
    assert_eq!(host_key_bits(&parts.concat()), bits);
  }
}

/// It is what an unknown server sent: any bytes, cut anywhere.
#[test]
fn a_damaged_hello_has_no_size() {
  let whole = [b"SSH-2.0-old\r\n".to_vec(), packet(&[20; 40]), reply(31, &rsa(8200))].concat();
  for length in 0..whole.len() {
    assert_eq!(host_key_bits(&whole[..length]), None, "{length}");
  }
  for place in 0..13 + 4 + 46 + 5 {
    for value in [0, 1, 0x7f, 0xff] {
      let mut damaged = whole.clone();
      damaged[place] = value;
      let bits = host_key_bits(&damaged);
      assert!(bits.is_none_or(|bits| bits == 8200), "{place}: {bits:?}");
    }
  }
}
