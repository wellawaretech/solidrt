use super::TempDir;
use crate::file_private;

#[test]
fn writes_the_content() {
  let dir = TempDir::new("file-private-content");
  let path = dir.join("key");
  file_private::write(&path, b"first").expect("write");
  file_private::write(&path, b"second").expect("write again");
  assert_eq!(std::fs::read(&path).expect("read"), b"second");
}

/// The permission bits of a file's mode.
#[cfg(unix)]
fn mode(path: &std::path::Path) -> u32 {
  use std::os::unix::fs::PermissionsExt;
  // The permission bits (the low nine and the three special ones).
  const PERMISSION_BITS: u32 = 0o7777;
  std::fs::metadata(path).expect("meta").permissions().mode() & PERMISSION_BITS
}

#[cfg(unix)]
#[test]
fn a_new_file_is_owner_only() {
  let dir = TempDir::new("file-private-new");
  let path = dir.join("key");
  file_private::write(&path, b"secret").expect("write");
  assert_eq!(mode(&path), 0o600);
}

/// A file that was readable by everyone is narrowed, not only rewritten.
#[cfg(unix)]
#[test]
fn an_existing_wider_file_is_narrowed() {
  use std::os::unix::fs::PermissionsExt;
  let dir = TempDir::new("file-private-wide");
  let path = dir.join("key");
  std::fs::write(&path, b"old").expect("write old");
  std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("widen");
  file_private::write(&path, b"secret").expect("write");
  assert_eq!(mode(&path), 0o600);
  assert_eq!(std::fs::read(&path).expect("read"), b"secret");
}
