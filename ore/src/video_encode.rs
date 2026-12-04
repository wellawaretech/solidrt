//! The video encoder fact, "video-encode": whether this device has an
//! encoder `record` can open (VP9 or VP8, either). The encoder itself is
//! forge's (libvpx; AMediaCodec on Android, OS code that moves here when
//! a feature touches it), so forge settles the fact through `report`:
//! off Android when `flux:video` loads (libvpx is linked), on Android from
//! a probe thread started then, and every `record()` corrects it. Reads
//! `Unknown` until one of those ran.

use crate::availability::{self, Availability, Facility};

/// The fact now.
pub fn availability() -> Availability {
  availability::of(Facility::VideoEncode)
}

/// Record what a probe or a `record()` found: an encoder (`Available`) or
/// none (`Unavailable`). Any thread.
pub fn report(found: bool) {
  availability::set(Facility::VideoEncode, if found { Availability::Available } else { Availability::Unavailable })
}
