use std::path::Path;

use super::TempDir;
use crate::file_replace;

fn set_read_only(path: &Path) {
  let mut permissions = std::fs::metadata(path).expect("meta").permissions();
  permissions.set_readonly(true);
  std::fs::set_permissions(path, permissions).expect("set read-only");
}

fn read_only(path: &Path) -> bool {
  std::fs::metadata(path).expect("meta").permissions().readonly()
}

/// Replace `to` (an old read-only file) with `from` (a new read-only one)
/// through `rename`, and check it.
fn replaces_a_read_only_file(dir: &Path, rename: impl Fn(&Path, &Path) -> std::io::Result<()>) {
  let (from, to) = (dir.join("new"), dir.join("old"));
  std::fs::write(&from, b"new").expect("write new");
  std::fs::write(&to, b"old").expect("write old");
  set_read_only(&from);
  set_read_only(&to);
  rename(&from, &to).expect("replace");
  assert_eq!(std::fs::read(&to).expect("read"), b"new");
  assert!(read_only(&to));
  assert!(!from.exists());
}

/// A failed `rename` over a read-only file leaves it as it was.
fn a_failed_one_keeps_the_flag(dir: &Path, rename: impl Fn(&Path, &Path) -> std::io::Result<()>) {
  let to = dir.join("kept");
  std::fs::write(&to, b"old").expect("write old");
  set_read_only(&to);
  assert!(rename(&dir.join("missing"), &to).is_err());
  assert_eq!(std::fs::read(&to).expect("read"), b"old");
  assert!(read_only(&to));
}

#[test]
fn a_read_only_file_is_replaced_and_the_new_one_keeps_its_flag() {
  let dir = TempDir::new("file-replace-read-only");
  replaces_a_read_only_file(&dir, file_replace::replace);
}

#[test]
fn a_failed_replace_leaves_a_read_only_file_read_only() {
  let dir = TempDir::new("file-replace-failed");
  a_failed_one_keeps_the_flag(&dir, file_replace::replace);
}

#[test]
fn a_missing_target_is_created() {
  let dir = TempDir::new("file-replace-missing");
  let (from, to) = (dir.join("new"), dir.join("old"));
  std::fs::write(&from, b"new").expect("write new");
  file_replace::replace(&from, &to).expect("replace");
  assert_eq!(std::fs::read(&to).expect("read"), b"new");
}

// The fallback for a system or file system without the one-call rename,
// run on its own.
#[cfg(windows)]
#[test]
fn the_fallback_replaces_a_read_only_file_and_keeps_a_failed_ones_flag() {
  use crate::file_replace::windows::rename_clearing_read_only;
  let dir = TempDir::new("file-replace-fallback");
  replaces_a_read_only_file(&dir, rename_clearing_read_only);
  a_failed_one_keeps_the_flag(&dir, rename_clearing_read_only);
}

/// A symlink at `link` to `target` with its own read-only flag set, or
/// `None` where this run may not make one (a privilege Windows asks for).
#[cfg(windows)]
fn read_only_link(target: &Path, link: &Path) -> Option<()> {
  use std::os::windows::fs::OpenOptionsExt;
  use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_WRITE_ATTRIBUTES,
  };
  if let Err(e) = std::os::windows::fs::symlink_file(target, link) {
    eprintln!("no symlink in this run ({e}): the read-only link case is not checked");
    return None;
  }
  let file = std::fs::OpenOptions::new()
    .access_mode(FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES)
    .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
    .open(link)
    .expect("open the link itself");
  let mut permissions = file.metadata().expect("the link's metadata").permissions();
  permissions.set_readonly(true);
  file.set_permissions(permissions).expect("set the link read-only");
  assert!(std::fs::symlink_metadata(link).expect("the link's metadata").permissions().readonly());
  Some(())
}

// The rename replaces a read-only link itself; the file it led to stays as
// it was. With the one-call rename and with the fallback.
#[cfg(windows)]
#[test]
fn a_read_only_symlink_is_replaced_itself() {
  use crate::file_replace::windows::rename_clearing_read_only;
  let dir = TempDir::new("file-replace-link");
  let renames: [fn(&Path, &Path) -> std::io::Result<()>; 2] = [file_replace::replace, rename_clearing_read_only];
  for (at, rename) in renames.into_iter().enumerate() {
    let (target, link, from) = (dir.join(format!("target{at}")), dir.join(format!("link{at}")), dir.join("new"));
    std::fs::write(&target, b"target").expect("write the target");
    if read_only_link(&target, &link).is_none() {
      return;
    }
    std::fs::write(&from, b"new").expect("write new");
    rename(&from, &link).expect("replace the link");
    let meta = std::fs::symlink_metadata(&link).expect("meta");
    assert!(!meta.file_type().is_symlink(), "the link is replaced by the file");
    assert_eq!(std::fs::read(&link).expect("read"), b"new");
    assert_eq!(std::fs::read(&target).expect("read the target"), b"target");
    assert!(!read_only(&target));
  }
}
