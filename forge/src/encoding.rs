//! The Encoding Standard's decoders, engine-free: what `TextDecoder` and
//! the body readers of the Fetch types (`text()`, `json()`) decode with.
//!
//! Backed by `encoding_rs`, the standard's implementation in Firefox, so
//! every encoding and label the standard lists is here: a label resolves as
//! the standard's "get an encoding" does (case-insensitive, surrounding
//! whitespace ignored, `latin1` to windows-1252), and a decoder removes only
//! its own encoding's BOM, as `TextDecoder` does.

use encoding_rs::{CoderResult, DecoderResult, Encoding, REPLACEMENT, UTF_8};

/// A decoder of one encoding with `TextDecoder`'s state: the bytes of a
/// character split across `stream` calls are held for the next call, and a
/// call that does not stream flushes and resets it.
pub struct Decoder {
  encoding: &'static Encoding,
  fatal: bool,
  ignore_bom: bool,
  /// The decoder of the stream in progress; `None` before the first call
  /// and after a call that ended the stream.
  inner: Option<encoding_rs::Decoder>,
}

/// A decode with `fatal` met a byte sequence that is no character of the
/// encoding.
#[derive(Debug, PartialEq, Eq)]
pub struct Malformed;

impl Decoder {
  /// The decoder for `label`; `None` for a label the standard does not
  /// know, and for the `replacement` encoding, which `TextDecoder` refuses.
  /// `fatal` makes a malformed sequence an error instead of U+FFFD;
  /// `ignore_bom` keeps a leading BOM in the output.
  pub fn for_label(label: &str, fatal: bool, ignore_bom: bool) -> Option<Decoder> {
    let encoding = Encoding::for_label(label.as_bytes())?;
    if encoding == REPLACEMENT {
      return None;
    }
    Some(Decoder { encoding, fatal, ignore_bom, inner: None })
  }

  /// The encoding's name as `TextDecoder.encoding` gives it: lower case
  /// ("utf-8", "windows-1252", "shift_jis").
  pub fn name(&self) -> String {
    self.encoding.name().to_ascii_lowercase()
  }

  /// Whether a malformed sequence is an error.
  pub fn fatal(&self) -> bool {
    self.fatal
  }

  /// Whether a leading BOM stays in the output.
  pub fn ignore_bom(&self) -> bool {
    self.ignore_bom
  }

  /// Decode `bytes`. With `stream` the bytes of a character cut off at the
  /// end are held for the next call; without it the decoder flushes them
  /// (U+FFFD, or `Malformed` when fatal) and starts over at the next call.
  /// A `Malformed` also starts the decoder over.
  pub fn decode(&mut self, bytes: &[u8], stream: bool) -> Result<String, Malformed> {
    let last = !stream;
    let (encoding, ignore_bom) = (self.encoding, self.ignore_bom);
    let decoder = self.inner.get_or_insert_with(|| match ignore_bom {
      true => encoding.new_decoder_without_bom_handling(),
      false => encoding.new_decoder_with_bom_removal(),
    });
    let decoded = match self.fatal {
      true => decode_fatal(decoder, bytes, last),
      false => Ok(decode_replacing(decoder, bytes, last)),
    };
    if last || decoded.is_err() {
      self.inner = None;
    }
    decoded
  }
}

/// Decode with U+FFFD for a malformed sequence.
fn decode_replacing(decoder: &mut encoding_rs::Decoder, bytes: &[u8], last: bool) -> String {
  let mut out = String::with_capacity(decoder.max_utf8_buffer_length(bytes.len()).unwrap_or(bytes.len()));
  let mut read = 0;
  loop {
    let (result, consumed, _) = decoder.decode_to_string(&bytes[read..], &mut out, last);
    read += consumed;
    match result {
      CoderResult::InputEmpty => return out,
      // The capacity is the decoder's own upper bound, so this is the
      // overflow-safe fallback of a bound that did not fit a usize.
      CoderResult::OutputFull => out.reserve(bytes.len() - read + RESERVE_STEP),
    }
  }
}

/// Decode, failing at the first malformed sequence.
fn decode_fatal(decoder: &mut encoding_rs::Decoder, bytes: &[u8], last: bool) -> Result<String, Malformed> {
  let mut out =
    String::with_capacity(decoder.max_utf8_buffer_length_without_replacement(bytes.len()).unwrap_or(bytes.len()));
  let mut read = 0;
  loop {
    let (result, consumed) = decoder.decode_to_string_without_replacement(&bytes[read..], &mut out, last);
    read += consumed;
    match result {
      DecoderResult::InputEmpty => return Ok(out),
      DecoderResult::Malformed(_, _) => return Err(Malformed),
      DecoderResult::OutputFull => out.reserve(bytes.len() - read + RESERVE_STEP),
    }
  }
}

/// What a decode adds to its output buffer, beyond the input left, when
/// the decoder's own bound did not fit: room for the longest character.
const RESERVE_STEP: usize = 4;

/// UTF-8 encode `text` into `out`, as many whole characters as fit (the
/// Encoding Standard's `encodeInto`): what was read, in UTF-16 code units
/// of the text, and what was written, in bytes.
pub fn encode_into(text: &str, out: &mut [u8]) -> (usize, usize) {
  let (mut read, mut written) = (0, 0);
  for c in text.chars() {
    let len = c.len_utf8();
    if written + len > out.len() {
      break;
    }
    c.encode_utf8(&mut out[written..written + len]);
    written += len;
    read += c.len_utf16();
  }
  (read, written)
}

/// The Encoding Standard's "UTF-8 decode": a leading UTF-8 BOM removed,
/// U+FFFD for each malformed sequence. What a body's `text()` and `json()`
/// read their bytes with.
pub fn utf8_decode(bytes: &[u8]) -> String {
  UTF_8.decode_with_bom_removal(bytes).0.into_owned()
}

/// The Encoding Standard's "UTF-8 decode without BOM": U+FFFD for each
/// malformed sequence, a leading BOM kept as U+FEFF. What the text values
/// of a `multipart/form-data` body decode with, as the Fetch standard says.
pub fn utf8_decode_without_bom(bytes: &[u8]) -> String {
  UTF_8.decode_without_bom_handling(bytes).0.into_owned()
}
