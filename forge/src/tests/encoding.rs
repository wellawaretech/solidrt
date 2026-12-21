// forge::encoding: labels as the Encoding Standard resolves them, the BOM
// rules, fatal decoding, a character split across streamed calls, and the
// UTF-8 decode of the body readers.

use crate::encoding::{encode_into, utf8_decode, utf8_decode_without_bom, Decoder, Malformed};

fn decoder(label: &str) -> Decoder {
  Decoder::for_label(label, false, false).expect("a known label")
}

#[test]
fn labels_resolve_as_the_standard_says() {
  assert_eq!(decoder("utf8").name(), "utf-8");
  assert_eq!(decoder("  UTF-8\n").name(), "utf-8");
  assert_eq!(decoder("latin1").name(), "windows-1252");
  assert_eq!(decoder("iso-8859-1").name(), "windows-1252");
  assert_eq!(decoder("Shift_JIS").name(), "shift_jis");
  assert_eq!(decoder("gbk").name(), "gbk");
  assert_eq!(decoder("utf-16").name(), "utf-16le");
  assert!(Decoder::for_label("no-such-encoding", false, false).is_none());
  // The standard's TextDecoder refuses the replacement encoding by label.
  assert!(Decoder::for_label("replacement", false, false).is_none());
  assert!(Decoder::for_label("iso-2022-kr", false, false).is_none());
}

#[test]
fn windows_1252_maps_the_c1_range() {
  /// The byte windows-1252 maps to the euro sign.
  const EURO_BYTE: u8 = 0x80;
  assert_eq!(decoder("latin1").decode(&[EURO_BYTE, b'a', 0xE9], false), Ok("\u{20AC}a\u{E9}".to_string()));
}

#[test]
fn only_the_encodings_own_bom_is_removed() {
  let utf8_bom = [0xEF, 0xBB, 0xBF, b'a'];
  assert_eq!(decoder("utf-8").decode(&utf8_bom, false), Ok("a".to_string()));
  let kept = Decoder::for_label("utf-8", false, true).expect("utf-8").decode(&utf8_bom, false);
  assert_eq!(kept, Ok("\u{FEFF}a".to_string()));
  let utf16_bom = [0xFF, 0xFE, b'a', 0];
  assert_eq!(decoder("utf-16le").decode(&utf16_bom, false), Ok("a".to_string()));
  assert_eq!(decoder("utf-16le").decode(&[b'a', 0], false), Ok("a".to_string()));
  // A UTF-16 BOM is no BOM to a UTF-8 decoder: decoded, not sniffed.
  assert_eq!(decoder("utf-8").decode(&utf16_bom, false), Ok("\u{FFFD}\u{FFFD}a\0".to_string()));
}

#[test]
fn fatal_fails_and_the_default_replaces() {
  let invalid = [b'a', 0xFF, b'b'];
  assert_eq!(decoder("utf-8").decode(&invalid, false), Ok("a\u{FFFD}b".to_string()));
  let mut fatal = Decoder::for_label("utf-8", true, false).expect("utf-8");
  assert_eq!(fatal.decode(&invalid, false), Err(Malformed));
  // The decoder starts over after the error.
  assert_eq!(fatal.decode(b"ok", false), Ok("ok".to_string()));
}

#[test]
fn a_character_split_across_streamed_calls_is_held() {
  let euro = "\u{20AC}".as_bytes();
  let mut utf8 = decoder("utf-8");
  assert_eq!(utf8.decode(&euro[..1], true), Ok(String::new()));
  assert_eq!(utf8.decode(&euro[1..], true), Ok("\u{20AC}".to_string()));
  // A cut-off character at the end of the stream is U+FFFD.
  assert_eq!(utf8.decode(&euro[..2], false), Ok("\u{FFFD}".to_string()));

  // "a" then HIRAGANA LETTER A, 0x82 0xA0 in Shift_JIS.
  let mut sjis = decoder("shift_jis");
  assert_eq!(sjis.decode(&[b'a', 0x82], true), Ok("a".to_string()));
  assert_eq!(sjis.decode(&[0xA0], false), Ok("\u{3042}".to_string()));
}

#[test]
fn the_bom_is_removed_once_per_stream() {
  let mut utf8 = decoder("utf-8");
  assert_eq!(utf8.decode(&[0xEF, 0xBB], true), Ok(String::new()));
  assert_eq!(utf8.decode(&[0xBF, b'a', 0xEF, 0xBB, 0xBF], false), Ok("a\u{FEFF}".to_string()));
  // A new stream removes it again.
  assert_eq!(utf8.decode(&[0xEF, 0xBB, 0xBF, b'b'], false), Ok("b".to_string()));
}

#[test]
fn utf8_decode_removes_the_bom_and_replaces() {
  assert_eq!(utf8_decode(&[0xEF, 0xBB, 0xBF, b'x', 0xC3]), "x\u{FFFD}");
  assert_eq!(utf8_decode(b""), "");
}

#[test]
fn utf8_decode_without_bom_keeps_the_bom_and_replaces() {
  assert_eq!(utf8_decode_without_bom(&[0xEF, 0xBB, 0xBF, b'x', 0xC3]), "\u{FEFF}x\u{FFFD}");
  assert_eq!(utf8_decode_without_bom(b""), "");
}

#[test]
fn encode_into_writes_whole_characters() {
  let mut out = [0u8; 4];
  // "a" (1 byte), U+00E9 (2), U+1F600 (4, two UTF-16 units): the emoji
  // does not fit after the first three bytes.
  assert_eq!(encode_into("a\u{E9}\u{1F600}", &mut out), (2, 3));
  assert_eq!(&out[..3], "a\u{E9}".as_bytes());
  let mut out = [0u8; 8];
  assert_eq!(encode_into("\u{1F600}b", &mut out), (3, 5));
  assert_eq!(encode_into("", &mut out), (0, 0));
  assert_eq!(encode_into("abc", &mut []), (0, 0));
}
