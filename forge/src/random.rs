//! Engine-free OS randomness: the operating system's random source, through
//! ring's `SystemRandom` (which asks the OS through the getrandom crate on
//! every target). For what must not be predicted: the boundary of a
//! `multipart/form-data` body and the WebSocket client's
//! `Sec-WebSocket-Key`.

use ring::rand::SecureRandom;

/// The OS random source did not answer. Not expected on any supported
/// platform; the caller decides what to do, nothing here panics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RandomError;

impl std::fmt::Display for RandomError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    write!(f, "the operating system's random source failed")
  }
}

impl std::error::Error for RandomError {}

/// Fill `bytes` from the OS random source.
pub fn fill(bytes: &mut [u8]) -> Result<(), RandomError> {
  ring::rand::SystemRandom::new().fill(bytes).map_err(|_| RandomError)
}
