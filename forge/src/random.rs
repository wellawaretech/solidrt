//! Engine-free randomness: AWS-LC's cryptographic generator (aws-lc-rs),
//! which the operating system seeds. For what must not be predicted: the
//! boundary of a `multipart/form-data` body, the WebSocket client's
//! `Sec-WebSocket-Key`, and forge::crypto's random values and UUIDs (its
//! key generation and ECDSA nonces draw from the same generator inside
//! AWS-LC). Nothing here is seeded by the host: a test or render host that
//! seeds `Math.random` for reproducible runs leaves this source as it is.

/// The random source did not answer. Not expected on any supported
/// platform; the caller decides what to do, nothing here panics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RandomError;

impl std::fmt::Display for RandomError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    write!(f, "the random source failed")
  }
}

impl std::error::Error for RandomError {}

/// Fill `bytes` from the random source.
pub fn fill(bytes: &mut [u8]) -> Result<(), RandomError> {
  aws_lc_rs::rand::fill(bytes).map_err(|_| RandomError)
}

/// The random source as aws-lc-rs's signing calls take it (they draw from
/// AWS-LC's own generator, the one `fill` reads).
pub(crate) fn system_random() -> aws_lc_rs::rand::SystemRandom {
  aws_lc_rs::rand::SystemRandom::new()
}
