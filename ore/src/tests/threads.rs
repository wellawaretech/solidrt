use crate::threads::kernel_name_prefix;

/// The bytes of a thread name the kernel keeps: `TASK_COMM_LEN` less its
/// NUL.
const KERNEL_NAME_MAX: usize = 15;

// A Rust thread name as the kernel holds it: cut at KERNEL_NAME_MAX bytes,
// wherever that lands.
fn kernel_cut(name: &str) -> &[u8] {
  &name.as_bytes()[..name.len().min(KERNEL_NAME_MAX)]
}

#[test]
fn an_ascii_name_is_kept_whole() {
  assert_eq!(kernel_name_prefix(kernel_cut("sol-ui")), Some("sol-ui"));
}

#[test]
fn a_name_of_the_kernel_limit_is_kept_whole() {
  let name = "isolate:abcdefg";
  assert_eq!(name.len(), KERNEL_NAME_MAX);
  assert_eq!(kernel_name_prefix(kernel_cut(name)), Some(name));
}

#[test]
fn a_cut_inside_a_two_byte_character_drops_that_character() {
  // 14 ASCII bytes, then the two bytes of U+00E9: the cut keeps the first.
  let cut = kernel_cut("isolate:abcdef\u{e9}");
  assert_eq!(cut.len(), KERNEL_NAME_MAX);
  assert_eq!(kernel_name_prefix(cut), Some("isolate:abcdef"));
}

#[test]
fn a_cut_inside_a_three_byte_character_drops_that_character() {
  // 13 ASCII bytes, then the three bytes of U+20AC: the cut keeps two.
  let cut = kernel_cut("isolate:abcde\u{20ac}");
  assert_eq!(cut.len(), KERNEL_NAME_MAX);
  assert_eq!(kernel_name_prefix(cut), Some("isolate:abcde"));
}

#[test]
fn an_empty_name_is_no_name() {
  assert_eq!(kernel_name_prefix(b""), None);
}

#[test]
fn a_name_invalid_from_its_first_byte_is_no_name() {
  // A lone continuation byte, then one that is never UTF-8.
  assert_eq!(kernel_name_prefix(b"\x80sol"), None);
  assert_eq!(kernel_name_prefix(b"\xffsol"), None);
}

#[test]
fn a_whole_four_byte_character_ends_the_name_before_it() {
  // 9 ASCII bytes, then the four bytes of U+1F600, then two more ASCII
  // bytes, all inside the kernel's limit: modified UTF-8 would write the
  // character as six bytes, so the prefix ends before it.
  let cut = kernel_cut("isolate:a\u{1f600}bc");
  assert_eq!(cut.len(), KERNEL_NAME_MAX);
  assert_eq!(kernel_name_prefix(cut), Some("isolate:a"));
}

#[test]
fn a_cut_inside_a_four_byte_character_drops_that_character() {
  // 13 ASCII bytes, then the four bytes of U+1F600: the cut keeps two.
  let cut = kernel_cut("isolate:abcde\u{1f600}");
  assert_eq!(cut.len(), KERNEL_NAME_MAX);
  assert_eq!(kernel_name_prefix(cut), Some("isolate:abcde"));
}

#[test]
fn a_name_of_only_a_four_byte_character_is_no_name() {
  assert_eq!(kernel_name_prefix("\u{1f600}".as_bytes()), None);
}

#[test]
fn a_name_valid_again_after_an_invalid_byte_ends_at_that_byte() {
  assert_eq!(kernel_name_prefix(b"ab\xffcd"), Some("ab"));
}
