//! What a server says before anything is encrypted.
//!
//! russh asks who a server is only after its signature was verified, and an
//! RSA key over `SSH_RSA_MAX_BITS` verifies nothing: russh reports a wrong
//! signature, as for a server that lies. So the first bytes of a connection
//! are kept until the handshake is done, to tell the two apart.

use russh::keys::PublicKey;
use tokio_util::io::InspectReader;

use super::keys::rsa_bits;
use super::transport::Duplex;

/// The most that is kept: room for the text ahead of the version line, the
/// algorithm lists, and the largest key that reads, of 16384 bits.
const HELLO_MAX_BYTES: usize = 64 * 1024;

/// How the version line begins; other lines can come before it (RFC 4253,
/// 4.2).
const VERSION_BEGIN: &[u8] = b"SSH-";

/// The messages whose first field is the host key: the answer of every key
/// exchange (RFC 4253, 8), and the last one of a group exchange (RFC 4419,
/// 3). The first number is a group there, which reads as no key.
const KEX_REPLIES: [u8; 2] = [31, 33];

/// Gives `keep` what arrives over `stream`, until it says that it needs no
/// more, and at most `HELLO_MAX_BYTES`.
pub(crate) fn listen(stream: Box<dyn Duplex>, mut keep: impl FnMut(&[u8]) -> bool + Send + Unpin) -> impl Duplex {
  let mut room = HELLO_MAX_BYTES;
  InspectReader::new(stream, move |bytes: &[u8]| {
    if room > 0 {
      let taken = &bytes[..bytes.len().min(room)];
      room = if keep(taken) { room - taken.len() } else { 0 };
    }
  })
}

/// The bits of the RSA key that a server presents in `heard`, `None` when it
/// presents none or one of another type.
pub(crate) fn host_key_bits(heard: &[u8]) -> Option<usize> {
  let lines = heard.split_inclusive(|byte| *byte == b'\n');
  let ahead: usize = lines.take_while(|line| !line.starts_with(VERSION_BEGIN)).map(<[u8]>::len).sum();
  let version = heard[ahead..].iter().position(|byte| *byte == b'\n')?;
  let mut rest = &heard[ahead + version + 1..];
  loop {
    // RFC 4253, 6: the length, the length of the padding, the payload.
    let packet = field(&mut rest)?;
    let (padding, body) = packet.split_first()?;
    let payload = body.get(..body.len().checked_sub((*padding).into())?)?;
    let (kind, mut fields) = payload.split_first()?;
    if KEX_REPLIES.contains(kind) {
      if let Some(key) = field(&mut fields).and_then(|key| PublicKey::from_bytes(key).ok()) {
        return rsa_bits(&key);
      }
    }
  }
}

/// Takes a length and as many bytes off the front of `rest`.
fn field<'a>(rest: &mut &'a [u8]) -> Option<&'a [u8]> {
  let (length, after) = rest.split_first_chunk::<4>()?;
  let (field, after) = after.split_at_checked(u32::from_be_bytes(*length) as usize)?;
  *rest = after;
  Some(field)
}
