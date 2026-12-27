use std::io::Write;
use std::path::Path;

use super::{symlink, TempDir};
use crate::file_new;
use crate::file_private::{self, Opened, Owner};

/// Whether only the owner reads the file at `path`: the permission bits (the
/// low nine and the three special ones).
#[cfg(unix)]
fn owner_only(path: &Path) -> bool {
  use std::os::unix::fs::PermissionsExt;
  const PERMISSION_BITS: u32 = 0o7777;
  std::fs::metadata(path).expect("meta").permissions().mode() & PERMISSION_BITS == 0o600
}

/// Whether only the owner reads the file at `path`: its access list takes
/// nothing from the folder and holds one entry, full access for this user.
#[cfg(windows)]
fn owner_only(path: &Path) -> bool {
  access::of(path) == access::Access { inherits: false, allowed: vec![(access::this_user(), access::FULL)] }
}

/// Reads an access list back, apart from the code that sets it: the user is
/// the one `whoami` names.
#[cfg(windows)]
mod access {
  use std::os::windows::ffi::OsStrExt;
  use std::path::Path;
  use std::ptr::null_mut;

  use windows_sys::Win32::Foundation::{LocalFree, ERROR_SUCCESS};
  use windows_sys::Win32::Security::Authorization::{ConvertSidToStringSidW, GetNamedSecurityInfoW, SE_FILE_OBJECT};
  use windows_sys::Win32::Security::{
    GetAce, GetSecurityDescriptorControl, ACCESS_ALLOWED_ACE, ACL, DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
    PSID, SE_DACL_PROTECTED,
  };
  use windows_sys::Win32::Storage::FileSystem::FILE_ALL_ACCESS;

  pub const FULL: u32 = FILE_ALL_ACCESS;

  /// The type of an entry that allows (winnt.h's ACCESS_ALLOWED_ACE_TYPE).
  const ALLOWS: u8 = 0;

  #[derive(Debug, PartialEq)]
  pub struct Access {
    pub inherits: bool,
    /// Who and what, per entry.
    pub allowed: Vec<(String, u32)>,
  }

  pub fn this_user() -> String {
    let out = std::process::Command::new("whoami").args(["/user", "/fo", "csv", "/nh"]).output().expect("whoami");
    let line = String::from_utf8_lossy(&out.stdout).into_owned();
    line.trim().rsplit(',').next().expect("the SID column").trim_matches('"').to_string()
  }

  pub fn of(path: &Path) -> Access {
    let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let (mut list, mut descriptor): (*mut ACL, PSECURITY_DESCRIPTOR) = (null_mut(), null_mut());
    // SAFETY: a NUL-terminated name and out pointers to locals; the
    // descriptor is freed below, after the last use of the list inside it.
    unsafe {
      let read = GetNamedSecurityInfoW(
        name.as_ptr(),
        SE_FILE_OBJECT,
        DACL_SECURITY_INFORMATION,
        null_mut(),
        null_mut(),
        &mut list,
        null_mut(),
        &mut descriptor,
      );
      assert_eq!(read, ERROR_SUCCESS);
      let (mut control, mut revision) = (0, 0);
      assert_ne!(GetSecurityDescriptorControl(descriptor, &mut control, &mut revision), 0);
      assert!(!list.is_null(), "no list: everyone has every access");
      let allowed = (0..u32::from((*list).AceCount)).map(|at| entry(list, at)).collect();
      LocalFree(descriptor);
      Access { inherits: control & SE_DACL_PROTECTED == 0, allowed }
    }
  }

  /// SAFETY: `list` is a valid list with an entry `at`.
  unsafe fn entry(list: *const ACL, at: u32) -> (String, u32) {
    let mut entry = null_mut();
    assert_ne!(GetAce(list, at, &mut entry), 0);
    let entry = entry.cast::<ACCESS_ALLOWED_ACE>();
    assert_eq!((*entry).Header.AceType, ALLOWS);
    let sid: PSID = (&raw mut (*entry).SidStart).cast();
    let mut text = null_mut();
    assert_ne!(ConvertSidToStringSidW(sid, &mut text), 0);
    let length = (0..).take_while(|&i| *text.add(i) != 0).count();
    let sid = String::from_utf16_lossy(std::slice::from_raw_parts(text, length));
    LocalFree(text.cast());
    (sid, (*entry).Mask)
  }
}

/// A file at `path` that others read too.
fn write_open_to_all(path: &Path, bytes: &[u8]) {
  std::fs::write(path, bytes).expect("write");
  #[cfg(unix)]
  {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o644)).expect("widen");
  }
  assert!(!owner_only(path));
}

#[test]
fn writes_the_content() {
  let dir = TempDir::new("file-private-content");
  let path = dir.join("key");
  file_private::write(&path, b"the first one").expect("write");
  file_private::write(&path, b"second").expect("write again");
  assert_eq!(std::fs::read(&path).expect("read"), b"second");
}

/// The file is private before anything is in it.
#[test]
fn a_new_file_is_owner_only() {
  let dir = TempDir::new("file-private-new");
  let path = dir.join("key");
  let Opened { mut file, made } = file_private::open(&path).expect("open");
  assert!(made.is_some());
  assert!(owner_only(&path));
  file.write_all(b"secret").expect("write");
  drop(file);
  assert!(owner_only(&path));
  assert_eq!(std::fs::read(&path).expect("read"), b"secret");
}

/// From the moment it exists: what `create_new` would still set is not set
/// yet here.
#[test]
fn a_new_file_is_owner_only_before_anything_is_set_on_it() {
  let dir = TempDir::new("file-private-moment");
  let path = dir.join("key");
  let mut looked = false;
  let look = |_: &std::fs::File| {
    looked = owner_only(&path);
    Ok(())
  };
  let _new = file_private::create_kept(&path, look).expect("create");
  assert!(looked);
}

/// A file that others could read is narrowed and cut, before the content
/// goes in.
#[test]
fn an_existing_wider_file_is_narrowed() {
  let dir = TempDir::new("file-private-wide");
  let path = dir.join("key");
  write_open_to_all(&path, b"old");
  let Opened { mut file, made } = file_private::open(&path).expect("open");
  assert!(made.is_none());
  assert!(owner_only(&path));
  assert_eq!(std::fs::read(&path).expect("read"), b"");
  file.write_all(b"secret").expect("write");
  drop(file);
  assert_eq!(std::fs::read(&path).expect("read"), b"secret");
}

/// Two folders with long names put the path past Windows' classic limit of
/// 260 characters, which `std::fs` reaches too.
#[test]
fn a_long_path_opens() {
  const NAME_CHARS: usize = 150;
  let dir = TempDir::new("file-private-long");
  let folder = dir.join("a".repeat(NAME_CHARS)).join("b".repeat(NAME_CHARS));
  std::fs::create_dir_all(&folder).expect("create the folders");
  let path = folder.join("key");
  file_private::write(&path, b"secret").expect("write");
  assert_eq!(std::fs::read(&path).expect("read"), b"secret");
}

/// A path the file cannot be made at is an error, and makes nothing.
#[test]
fn a_missing_folder_is_an_error() {
  let dir = TempDir::new("file-private-missing");
  let path = dir.join("no-such-folder").join("key");
  let error = file_private::write(&path, b"secret").expect_err("no folder");
  assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
}

/// The owner of a file can open it up again, so a file of another user is
/// refused before anything about it changes.
#[test]
fn a_file_of_another_user_is_refused_untouched() {
  let dir = TempDir::new("file-private-owner");
  let path = dir.join("key");
  write_open_to_all(&path, b"theirs");
  let theirs = crate::file_id::of_entry(&path).expect("an id");
  let owns = |file: &std::fs::File| Ok(crate::file_id::of_open(file).as_ref() != Some(&theirs));
  let error = file_private::open_existing(&path, owns).expect_err("another user's");
  assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
  assert!(error.to_string().contains("another user"), "{error}");
  is_untouched(&dir, &path);
}

/// The one file in `dir` is as `write_open_to_all` left it at `path`.
fn is_untouched(dir: &Path, path: &Path) {
  assert!(!owner_only(path));
  assert_eq!(std::fs::read(path).expect("read"), b"theirs");
  assert_eq!(std::fs::read_dir(dir).expect("the folder").count(), 1);
}

/// A file system without owners shows this process another one for its own
/// files too. The refusal does not blame a user that is not there.
#[test]
fn a_file_system_that_shows_another_owner_for_all_keeps_no_permissions() {
  let dir = TempDir::new("file-private-no-owners");
  let path = dir.join("key");
  write_open_to_all(&path, b"theirs");
  let another = Owner::another();
  let error = file_private::open_existing(&path, |file| another.owns(file)).expect_err("no owners");
  assert_eq!(error.kind(), std::io::ErrorKind::Unsupported);
  assert!(error.to_string().contains("keeps no permissions"), "{error}");
  is_untouched(&dir, &path);
}

/// A pipe with a reader opens; without one the open would wait for it.
#[cfg(unix)]
#[test]
fn a_pipe_is_refused_without_waiting() {
  use std::os::unix::fs::OpenOptionsExt;
  let dir = TempDir::new("file-private-pipe");
  let path = dir.join("key");
  let made = std::process::Command::new("mkfifo").arg(&path).status().expect("mkfifo");
  assert!(made.success());
  file_private::write(&path, b"secret").expect_err("a pipe without a reader");
  let _reader =
    std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(&path).expect("open the read end");
  let error = file_private::write(&path, b"secret").expect_err("a pipe with a reader");
  assert!(error.to_string().contains("no regular file"), "{error}");
}

#[test]
fn a_folder_is_refused() {
  let dir = TempDir::new("file-private-folder");
  let path = dir.join("key");
  std::fs::create_dir(&path).expect("create the folder");
  file_private::write(&path, b"secret").expect_err("a folder");
  assert!(path.is_dir());
}

/// An app that asks "is there a key" does not find an empty one.
#[test]
fn a_new_file_that_cannot_be_private_is_removed() {
  let dir = TempDir::new("file-private-refused");
  let path = dir.join("key");
  let refuse = |_: &std::fs::File| Err(std::io::Error::other("refused"));
  file_private::create_kept(&path, refuse).expect_err("refused");
  assert!(!path.exists());
}

#[test]
fn a_failed_write_removes_only_a_file_it_made() {
  let dir = TempDir::new("file-private-failed");
  let path = dir.join("key");
  let fail = |_: &mut std::fs::File| Err(std::io::Error::other("disk full"));
  file_private::fill(&path, fail).expect_err("failed");
  assert!(!path.exists());
  std::fs::write(&path, b"old").expect("write");
  file_private::fill(&path, fail).expect_err("failed");
  assert!(path.exists());
}

/// Another writer's file, renamed over the one this write made, is not this
/// write's to remove.
#[test]
fn a_failure_leaves_a_file_that_took_the_place_of_its_own() {
  let dir = TempDir::new("file-private-replaced");
  let (path, other) = (dir.join("key"), dir.join("other"));
  let replace = || {
    std::fs::write(&other, b"theirs").expect("write");
    crate::file_replace::replace(&other, &path).expect("replace");
    Err(std::io::Error::other("failed"))
  };
  file_private::fill(&path, |_| replace()).expect_err("failed");
  assert_eq!(std::fs::read(&path).expect("read"), b"theirs");
  std::fs::remove_file(&path).expect("remove");
  file_private::create_kept(&path, |_| replace()).expect_err("failed");
  assert_eq!(std::fs::read(&path).expect("read"), b"theirs");
}

/// The file was there for the create-new and gone for the open after it.
#[test]
fn a_file_that_goes_away_between_the_two_opens_is_made() {
  let dir = TempDir::new("file-private-gone");
  let path = dir.join("key");
  std::fs::write(&path, b"old").expect("write");
  let opened = file_private::open_around(&path, || std::fs::remove_file(&path).expect("remove")).expect("open");
  assert!(opened.made.is_some());
  assert!(owner_only(&path));
}

#[test]
fn a_symlink_to_a_missing_file_ends_the_rounds() {
  let dir = TempDir::new("file-private-rounds");
  let path = dir.join("key");
  if !symlink(&dir.join("missing"), &path) {
    return;
  }
  let mut rounds = 0;
  let error = file_private::open_around(&path, || rounds += 1).expect_err("missing");
  assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
  assert_eq!(rounds, file_private::MAX_OPEN_ROUNDS);
}

/// Both ways to make a file say `AlreadyExists` for what is at `path`.
fn both_find_it_taken(path: &Path) {
  let errors = [file_private::create_new(path), file_new::create(path)].map(|made| made.expect_err("taken"));
  for error in errors {
    assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists, "{error}");
  }
}

#[test]
fn a_folder_takes_the_name() {
  let dir = TempDir::new("file-private-taken-folder");
  let path = dir.join("key");
  std::fs::create_dir(&path).expect("create the folder");
  both_find_it_taken(&path);
  assert!(path.is_dir());
}

#[cfg(windows)]
#[test]
fn a_junction_takes_the_name() {
  let dir = TempDir::new("file-private-taken-junction");
  let (path, elsewhere) = (dir.join("key"), dir.join("elsewhere"));
  std::fs::create_dir(&elsewhere).expect("create the folder");
  let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).args([&path, &elsewhere]).output();
  assert!(made.expect("mklink").status.success());
  both_find_it_taken(&path);
  // One that leads nowhere is there all the same.
  std::fs::remove_dir(&elsewhere).expect("remove the folder");
  both_find_it_taken(&path);
}

/// A new file never follows a symlink somebody left at its name.
#[test]
fn create_new_refuses_a_name_that_is_taken() {
  let dir = TempDir::new("file-private-taken");
  let path = dir.join("key");
  std::fs::write(&path, b"old").expect("write");
  both_find_it_taken(&path);
  assert_eq!(std::fs::read(&path).expect("read"), b"old");
}

#[test]
fn create_new_does_not_follow_a_symlink() {
  let dir = TempDir::new("file-private-link");
  let (path, elsewhere) = (dir.join("key"), dir.join("elsewhere"));
  if !symlink(&elsewhere, &path) {
    return;
  }
  both_find_it_taken(&path);
  assert!(!elsewhere.exists());
}

/// An entry a folder hands to its new files holds beside the mode 0600.
#[cfg(target_os = "macos")]
mod access_lists {
  use super::*;

  /// `ls -le` prints each entry of the list on a line of its own.
  fn entries(path: &Path) -> usize {
    let out = std::process::Command::new("/bin/ls").arg("-le").arg(path).output().expect("ls");
    String::from_utf8_lossy(&out.stdout).lines().count() - 1
  }

  /// A folder whose new files are readable by everyone, by its access list.
  fn shared_folder(name: &str) -> TempDir {
    let dir = TempDir::new(name);
    let entry = "everyone allow read,write,file_inherit,directory_inherit";
    let set = std::process::Command::new("/bin/chmod").args(["+a", entry]).arg(dir.join("")).status().expect("chmod");
    assert!(set.success());
    let probe = dir.join("probe");
    std::fs::write(&probe, b"").expect("write");
    assert_eq!(entries(&probe), 1);
    dir
  }

  /// Before `keep_private` looks at it: no moment in which others open it.
  #[test]
  fn a_new_file_takes_none_from_its_folder() {
    let dir = shared_folder("file-private-acl-new");
    let path = dir.join("key");
    let _new = file_private::create_kept(&path, |_| Ok(())).expect("create");
    assert_eq!(entries(&path), 0);
    assert!(owner_only(&path));
  }

  #[test]
  fn an_existing_file_loses_its_own() {
    let dir = shared_folder("file-private-acl-old");
    let path = dir.join("key");
    std::fs::write(&path, b"old").expect("write");
    assert_eq!(entries(&path), 1);
    file_private::write(&path, b"secret").expect("write");
    assert_eq!(entries(&path), 0);
    assert!(owner_only(&path));
  }
}
