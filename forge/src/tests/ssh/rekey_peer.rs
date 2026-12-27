//! A server written by hand, just large enough to change its host key on a
//! rekey: russh's own server cannot, and nothing can stand between two sides
//! whose keys belong to both. curve25519-sha256, ssh-ed25519 and
//! aes128-gcm@openssh.com (RFC 4253, 5647, 8731), and it takes every login.

use aws_lc_rs::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_128_GCM};
use aws_lc_rs::agreement::{agree_ephemeral, EphemeralPrivateKey, UnparsedPublicKey, X25519};
use aws_lc_rs::digest::{digest, SHA256};
use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{Ed25519KeyPair, KeyPair};
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};

const VERSION: &str = "SSH-2.0-rekey-peer";

const DISCONNECT: u8 = 1;
const SERVICE_REQUEST: u8 = 5;
const SERVICE_ACCEPT: u8 = 6;
const KEXINIT: u8 = 20;
const NEWKEYS: u8 = 21;
const ECDH_INIT: u8 = 30;
const ECDH_REPLY: u8 = 31;
const USERAUTH_REQUEST: u8 = 50;
const USERAUTH_SUCCESS: u8 = 52;
const GLOBAL_REQUEST: u8 = 80;
const REQUEST_FAILURE: u8 = 82;

const GCM_TAG_BYTES: usize = 16;
const GCM_BLOCK_BYTES: usize = 16;
const PLAIN_BLOCK_BYTES: usize = 8;

fn string(out: &mut Vec<u8>, bytes: &[u8]) {
  out.extend((bytes.len() as u32).to_be_bytes());
  out.extend(bytes);
}

/// A positive number (RFC 4251, 5).
fn mpint(out: &mut Vec<u8>, bytes: &[u8]) {
  let start = bytes.iter().position(|byte| *byte != 0).unwrap_or(bytes.len());
  let mut number = bytes[start..].to_vec();
  if number.first().is_some_and(|byte| byte & 0x80 != 0) {
    number.insert(0, 0);
  }
  string(out, &number);
}

/// One direction's cipher.
struct Cipher {
  key: LessSafeKey,
  fixed: [u8; 4],
  count: u64,
}

impl Cipher {
  fn new(key: &[u8], iv: &[u8]) -> Cipher {
    Cipher {
      key: LessSafeKey::new(UnboundKey::new(&AES_128_GCM, &key[..16]).expect("an AES key")),
      fixed: iv[..4].try_into().expect("4 bytes"),
      count: u64::from_be_bytes(iv[4..12].try_into().expect("8 bytes")),
    }
  }

  fn nonce(&mut self) -> Nonce {
    let mut nonce = [0; 12];
    nonce[..4].copy_from_slice(&self.fixed);
    nonce[4..].copy_from_slice(&self.count.to_be_bytes());
    self.count = self.count.wrapping_add(1);
    Nonce::assume_unique_for_key(nonce)
  }
}

pub(super) struct RekeyPeer {
  stream: DuplexStream,
  client_version: Vec<u8>,
  session_id: Option<Vec<u8>>,
  seal: Option<Cipher>,
  open: Option<Cipher>,
  /// The login request it accepted.
  pub(super) login: Vec<u8>,
}

impl RekeyPeer {
  /// The handshake with `key`, then the login.
  pub(super) async fn accept(mut stream: DuplexStream, key: &Ed25519KeyPair) -> RekeyPeer {
    stream.write_all(format!("{VERSION}\r\n").as_bytes()).await.expect("the version goes out");
    let mut line = Vec::new();
    while !line.ends_with(b"\r\n") {
      line.push(stream.read_u8().await.expect("the client's version"));
    }
    line.truncate(line.len() - 2);
    let mut peer =
      RekeyPeer { stream, client_version: line, session_id: None, seal: None, open: None, login: Vec::new() };
    assert!(peer.exchange_keys(key).await, "the first key is accepted");
    peer.expect(SERVICE_REQUEST).await;
    let mut accept = vec![SERVICE_ACCEPT];
    string(&mut accept, b"ssh-userauth");
    peer.send(&accept).await;
    peer.login = peer.expect(USERAUTH_REQUEST).await;
    peer.send(&[USERAUTH_SUCCESS]).await;
    peer
  }

  /// A key exchange that this side starts, signed with `key`. Returns
  /// whether the client finished it.
  pub(super) async fn exchange_keys(&mut self, key: &Ed25519KeyPair) -> bool {
    let mut server_init = vec![KEXINIT];
    server_init.extend([7; 16]);
    for list in [
      "curve25519-sha256",
      "ssh-ed25519",
      "aes128-gcm@openssh.com",
      "aes128-gcm@openssh.com",
      "hmac-sha2-256",
      "hmac-sha2-256",
      "none",
      "none",
      "",
      "",
    ] {
      string(&mut server_init, list.as_bytes());
    }
    server_init.extend([0; 5]);
    self.send(&server_init).await;
    let client_init = self.expect(KEXINIT).await;
    let ecdh = self.expect(ECDH_INIT).await;
    let client_point = &ecdh[5..];

    let random = SystemRandom::new();
    let private = EphemeralPrivateKey::generate(&X25519, &random).expect("an X25519 key");
    let public = private.compute_public_key().expect("its public half").as_ref().to_vec();
    let secret = agree_ephemeral(private, UnparsedPublicKey::new(&X25519, client_point), "no secret", |secret| {
      Ok(secret.to_vec())
    })
    .expect("a shared secret");

    let mut host_key = Vec::new();
    string(&mut host_key, b"ssh-ed25519");
    string(&mut host_key, key.public_key().as_ref());
    let mut hashed = Vec::new();
    for part in
      [&self.client_version[..], VERSION.as_bytes(), &client_init, &server_init, &host_key, client_point, &public]
    {
      string(&mut hashed, part);
    }
    mpint(&mut hashed, &secret);
    let hash = digest(&SHA256, &hashed).as_ref().to_vec();
    let session_id = self.session_id.get_or_insert_with(|| hash.clone()).clone();

    let mut signature = Vec::new();
    string(&mut signature, b"ssh-ed25519");
    string(&mut signature, key.sign(&hash).as_ref());
    let mut reply = vec![ECDH_REPLY];
    for part in [&host_key, &public, &signature] {
      string(&mut reply, part);
    }
    self.send(&reply).await;
    self.send(&[NEWKEYS]).await;

    let derive = |letter: u8| {
      let mut input = Vec::new();
      mpint(&mut input, &secret);
      input.extend(&hash);
      input.push(letter);
      input.extend(&session_id);
      digest(&SHA256, &input).as_ref().to_vec()
    };
    self.seal = Some(Cipher::new(&derive(b'D'), &derive(b'B')));
    // The client's NEWKEYS still comes under the old keys.
    loop {
      match self.receive().await.as_deref() {
        Some([NEWKEYS, ..]) => break,
        Some(_) => {}
        None => return false,
      }
    }
    self.open = Some(Cipher::new(&derive(b'C'), &derive(b'A')));
    true
  }

  /// Waits for the client's goodbye and the end of its side.
  pub(super) async fn goodbye(&mut self) {
    self.expect(DISCONNECT).await;
    assert!(self.receive().await.is_none(), "nothing comes after the goodbye");
  }

  /// Whether the client answers a request.
  pub(super) async fn ping(&mut self) -> bool {
    let mut request = vec![GLOBAL_REQUEST];
    string(&mut request, b"keepalive@openssh.com");
    request.push(1);
    self.send(&request).await;
    while let Some(packet) = self.receive().await {
      if matches!(packet[0], 81 | REQUEST_FAILURE) {
        return true;
      }
    }
    false
  }

  async fn expect(&mut self, kind: u8) -> Vec<u8> {
    loop {
      let packet = self.receive().await.expect("the client goes on");
      if packet[0] == kind {
        return packet;
      }
    }
  }

  async fn send(&mut self, payload: &[u8]) {
    let (block, ahead) = if self.seal.is_some() { (GCM_BLOCK_BYTES, 0) } else { (PLAIN_BLOCK_BYTES, 4) };
    let unpadded = ahead + 1 + payload.len();
    let mut padding = block - unpadded % block;
    if padding < 4 {
      padding += block;
    }
    let length = ((1 + payload.len() + padding) as u32).to_be_bytes();
    let mut body = vec![padding as u8];
    body.extend(payload);
    body.resize(body.len() + padding, 0);
    if let Some(cipher) = &mut self.seal {
      let nonce = cipher.nonce();
      cipher.key.seal_in_place_append_tag(nonce, Aad::from(length), &mut body).expect("a sealed packet");
    }
    // A client that refused the key is gone, which the next read shows.
    let _ = self.stream.write_all(&[&length[..], &body].concat()).await;
  }

  /// The next packet's payload, `None` when the client closed.
  async fn receive(&mut self) -> Option<Vec<u8>> {
    let mut length = [0; 4];
    self.stream.read_exact(&mut length).await.ok()?;
    let sealed = if self.open.is_some() { GCM_TAG_BYTES } else { 0 };
    let mut body = vec![0; u32::from_be_bytes(length) as usize + sealed];
    self.stream.read_exact(&mut body).await.ok()?;
    if let Some(cipher) = &mut self.open {
      let nonce = cipher.nonce();
      cipher.key.open_in_place(nonce, Aad::from(length), &mut body).expect("a packet under the current keys");
      body.truncate(body.len() - GCM_TAG_BYTES);
    }
    let payload = body.len() - body[0] as usize;
    Some(body[1..payload].to_vec())
  }
}
