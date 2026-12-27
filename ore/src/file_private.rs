//! A file only its owner reads: a private key, a token. A new file is
//! private from the moment it exists, and an existing one is made private
//! before it is cut and the content goes in (a write followed by a `chmod`
//! leaves it readable in between, under the usual umask).
//!
//! When the file cannot be made private, the open fails. A file it made is
//! removed again, unless another one took its place (`file_new`), and an
//! existing one keeps its content. It fails for:
//!
//! - an existing file of another user, who could open it up again;
//! - something that is no regular file (a pipe, a device);
//! - a file system that keeps no permissions (FAT, the shared storage of
//!   Android, some mounts and shares). Such a one can answer that it set
//!   them, so the open asks what it keeps. It can also show one owner for
//!   every file, so a file that another user seems to own is compared with a
//!   new one beside it before the refusal says whose it is.
//!
//! What private is, per platform:
//!
//! - unix: the mode 0600. On Apple's systems no access list either: its
//!   entries hold beside the mode, whatever it says, and a folder can hand
//!   them to each new file.
//! - Windows: an access list with one entry, full access for the user this
//!   process runs as, that takes nothing from its folder. An administrator
//!   can still take the file over, as root can on unix.
//!
//! A program that had an existing file open before keeps its access: the
//! system checks it at the open. A new file, renamed over the old one
//! (`file_replace`), has no such reader.

use std::fs::File;
use std::io::{Error, ErrorKind, Result, Write};
use std::path::Path;

use crate::file_new::{self, NewFile};

#[cfg(unix)]
use unix as os;
#[cfg(windows)]
use windows as os;

#[cfg(test)]
pub(crate) use os::Owner;

/// A file `open` gave.
#[derive(Debug)]
pub struct Opened {
  /// Set when this open made the file: it was not there before, and is
  /// removed again unless the caller keeps it.
  pub made: Option<NewFile>,
  pub file: File,
}

/// Make the file at `path`, private (see the module doc for what that is on
/// each platform), and open it for writing; blocking. `AlreadyExists` when
/// anything is at `path`, a symlink too, whatever it leads to.
pub fn create_new(path: &Path) -> Result<(NewFile, File)> {
  create_kept(path, os::keep_private)
}

/// `create_new` with `keep` in place of what makes sure of the new file: a
/// file it refuses is removed.
pub(crate) fn create_kept(path: &Path, keep: impl FnOnce(&File) -> Result<()>) -> Result<(NewFile, File)> {
  let file = os::create_new(path).map_err(|e| file_new::taken(path, e))?;
  let made = NewFile::new(path, &file);
  keep(&file)?;
  Ok((made, file))
}

/// The most rounds `open` takes when the file at the path goes away each
/// time between the two opens: another writer that makes and removes it in
/// step with this one. A symlink to a missing file takes them all.
pub(crate) const MAX_OPEN_ROUNDS: usize = 8;

/// Open the file at `path` for writing, empty and private, making it if
/// missing; blocking. A symlink is followed to a file that exists; one to a
/// missing file is a `NotFound`.
pub fn open(path: &Path) -> Result<Opened> {
  open_around(path, || ())
}

/// `open`, with `between` run each time the path was taken, before the file
/// there is opened.
pub(crate) fn open_around(path: &Path, mut between: impl FnMut()) -> Result<Opened> {
  let mut round = 1;
  loop {
    match create_new(path) {
      Ok((made, file)) => return Ok(Opened { made: Some(made), file }),
      Err(e) if e.kind() == ErrorKind::AlreadyExists => between(),
      Err(e) => return Err(e),
    }
    let owner = os::Owner::this_process()?;
    match open_existing(path, |file| owner.owns(file)) {
      Ok(file) => return Ok(Opened { made: None, file }),
      Err(e) if e.kind() == ErrorKind::NotFound && round < MAX_OPEN_ROUNDS => round += 1,
      Err(e) => return Err(e),
    }
  }
}

/// Open the file at `path`, and cut it once it is private. `owns` says whether
/// a file is this user's.
pub(crate) fn open_existing(path: &Path, owns: impl Fn(&File) -> Result<bool>) -> Result<File> {
  let file = os::open_existing(path)?;
  if !os::is_regular(&file)? {
    return Err(Error::new(ErrorKind::InvalidInput, "it is no regular file, so it cannot be private"));
  }
  os::check_keeps_permissions(&file)?;
  if !owns(&file)? {
    return Err(match owns_new_files(path, owns) {
      Ok(false) => keeps_no_permissions(),
      // Without a new file to compare with, what the system says stands.
      Ok(true) | Err(_) => {
        Error::new(ErrorKind::PermissionDenied, "the file belongs to another user, so it cannot be private")
      }
    });
  }
  os::keep_private(&file)?;
  file.set_len(0)?;
  Ok(file)
}

/// Whether a file that this process makes beside the one at `path` is this
/// user's. It is, unless the file system keeps no owners.
fn owns_new_files(path: &Path, owns: impl Fn(&File) -> Result<bool>) -> Result<bool> {
  // Its real path: a symlink can be in another file system than the file.
  let (made, file) = file_new::create_beside(&path.canonicalize()?, file_new::create)?;
  let owned = owns(&file);
  // Before the open file (`NewFile`).
  drop(made);
  owned
}

/// Write `bytes` to `path` as a private file (`open`), replacing what was
/// there; blocking. A failed write removes a file it made.
pub fn write(path: &Path, bytes: &[u8]) -> Result<()> {
  fill(path, |file| file.write_all(bytes))
}

/// `write` with `write` in place of the bytes.
pub(crate) fn fill(path: &Path, write: impl FnOnce(&mut File) -> Result<()>) -> Result<()> {
  // In this order: the file is still open when a failure drops `made`.
  let Opened { mut file, made } = open(path)?;
  write(&mut file)?;
  if let Some(made) = made {
    made.keep();
  }
  Ok(())
}

/// The error on a file system that does not keep what private needs.
fn keeps_no_permissions() -> Error {
  Error::new(ErrorKind::Unsupported, "the file system keeps no permissions, so the file cannot be private")
}

#[cfg(unix)]
mod unix {
  use std::fs::{File, OpenOptions, Permissions};
  use std::io::Result;
  use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
  use std::path::Path;

  /// Read and write for the owner, nothing for the group and the others.
  const OWNER_ONLY_MODE: u32 = 0o600;

  /// The bits of a mode that are for the group and the others.
  const OTHERS_MODE: u32 = 0o077;

  /// The user a private file has to belong to, by its id.
  pub(crate) struct Owner(u32);

  impl Owner {
    pub(super) fn this_process() -> Result<Owner> {
      Ok(Owner(rustix::process::geteuid().as_raw()))
    }

    /// Another user than the one this process runs as.
    #[cfg(test)]
    pub(crate) fn another() -> Owner {
      Owner(rustix::process::geteuid().as_raw() + 1)
    }

    pub(crate) fn owns(&self, file: &File) -> Result<bool> {
      Ok(file.metadata()?.uid() == self.0)
    }
  }

  #[cfg(not(any(target_os = "macos", target_os = "ios")))]
  pub(super) fn create_new(path: &Path) -> Result<File> {
    OpenOptions::new().write(true).create_new(true).mode(OWNER_ONLY_MODE).open(path)
  }

  #[cfg(any(target_os = "macos", target_os = "ios"))]
  pub(super) fn create_new(path: &Path) -> Result<File> {
    super::access_list::create_new(path, OWNER_ONLY_MODE as libc::mode_t)
  }

  /// Without waiting for the other end of a pipe, and without taking a
  /// terminal over: what it is, is looked at after the open. On a regular
  /// file the flags change nothing.
  pub(super) fn open_existing(path: &Path) -> Result<File> {
    OpenOptions::new().write(true).custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY).open(path)
  }

  pub(super) fn is_regular(file: &File) -> Result<bool> {
    Ok(file.metadata()?.is_file())
  }

  /// Only a change tells (`keep_private` reads it back).
  pub(super) fn check_keeps_permissions(_file: &File) -> Result<()> {
    Ok(())
  }

  /// Make the open file private. The mode of the open holds for a file it
  /// made, less the umask; one that was there has its own.
  pub(super) fn keep_private(file: &File) -> Result<()> {
    file.set_permissions(Permissions::from_mode(OWNER_ONLY_MODE))?;
    if file.metadata()?.permissions().mode() & OTHERS_MODE != 0 {
      return Err(super::keeps_no_permissions());
    }
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    super::access_list::remove(file)?;
    Ok(())
  }
}

/// The access list of a file on Apple's systems (`man 3 acl`, `man 3
/// filesec`), in the C library; the libc crate does not have these calls.
#[cfg(any(target_os = "macos", target_os = "ios"))]
mod access_list {
  use std::ffi::{c_char, c_int, c_uint, c_void, CString};
  use std::fs::File;
  use std::io::{Error, ErrorKind, Result};
  use std::os::fd::{AsRawFd, FromRawFd};
  use std::os::unix::ffi::OsStrExt;
  use std::path::Path;
  use std::ptr::{null_mut, NonNull};

  // sys/acl.h.
  /// The one type of list in use.
  const ACL_TYPE_EXTENDED: c_uint = 0x100;
  /// The list takes no entry from the folder.
  const ACL_FLAG_NO_INHERIT: c_uint = 1 << 17;

  // The properties of a `filesec_t` (sys/fcntl.h).
  const FILESEC_MODE: c_uint = 4;
  const FILESEC_ACL: c_uint = 5;

  extern "C" {
    fn acl_init(count: c_int) -> *mut c_void;
    fn acl_get_fd_np(fd: c_int, kind: c_uint) -> *mut c_void;
    fn acl_set_fd_np(fd: c_int, acl: *mut c_void, kind: c_uint) -> c_int;
    fn acl_get_flagset_np(object: *mut c_void, flags: *mut *mut c_void) -> c_int;
    fn acl_add_flag_np(flags: *mut c_void, flag: c_uint) -> c_int;
    fn acl_free(object: *mut c_void) -> c_int;
    fn filesec_init() -> *mut c_void;
    fn filesec_set_property(security: *mut c_void, property: c_uint, value: *const c_void) -> c_int;
    fn filesec_free(security: *mut c_void);
    fn openx_np(path: *const c_char, flags: c_int, security: *mut c_void) -> c_int;
  }

  /// A call that answers zero for a success.
  fn check(answer: c_int) -> Result<()> {
    match answer {
      0 => Ok(()),
      _ => Err(Error::last_os_error()),
    }
  }

  /// A list the library allocated, freed on drop.
  struct List(NonNull<c_void>);

  impl List {
    fn empty() -> Result<List> {
      // SAFETY: a count, no pointer.
      List::owned(unsafe { acl_init(0) })
    }

    fn owned(list: *mut c_void) -> Result<List> {
      NonNull::new(list).map(List).ok_or_else(Error::last_os_error)
    }
  }

  impl Drop for List {
    fn drop(&mut self) {
      // SAFETY: a list the library allocated, freed once, here.
      unsafe { acl_free(self.0.as_ptr()) };
    }
  }

  /// What a new file gets, freed on drop.
  struct Security(NonNull<c_void>);

  impl Drop for Security {
    fn drop(&mut self) {
      // SAFETY: what `filesec_init` allocated, freed once, here.
      unsafe { filesec_free(self.0.as_ptr()) };
    }
  }

  /// Make the file at `path` with `mode` and no access list, the folder's
  /// entries kept out from the start: an open that takes them, and a removal
  /// after it, leaves a moment for another user to open the file.
  pub(super) fn create_new(path: &Path, mode: libc::mode_t) -> Result<File> {
    let name = CString::new(path.as_os_str().as_bytes())?;
    let list = List::empty()?;
    let mut flags = null_mut();
    // SAFETY: a live list, and an out pointer to a local that then points
    // into that list.
    unsafe {
      check(acl_get_flagset_np(list.0.as_ptr(), &mut flags))?;
      check(acl_add_flag_np(flags, ACL_FLAG_NO_INHERIT))?;
    }
    // SAFETY: no argument.
    let security = Security(NonNull::new(unsafe { filesec_init() }).ok_or_else(Error::last_os_error)?);
    // SAFETY: a live `filesec_t`, and pointers to a mode and to a list,
    // which the calls copy.
    unsafe {
      check(filesec_set_property(security.0.as_ptr(), FILESEC_MODE, (&raw const mode).cast()))?;
      check(filesec_set_property(security.0.as_ptr(), FILESEC_ACL, (&raw const list.0).cast()))?;
    }
    let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_CLOEXEC;
    loop {
      // SAFETY: a NUL-terminated name and a live `filesec_t`.
      match unsafe { openx_np(name.as_ptr(), flags, security.0.as_ptr()) } {
        -1 => {
          let error = Error::last_os_error();
          // A signal cut the open short, as std's own open tries again.
          if error.kind() != ErrorKind::Interrupted {
            return Err(error);
          }
        }
        // SAFETY: a descriptor the call just returned, owned by nothing else.
        fd => return Ok(unsafe { File::from_raw_fd(fd) }),
      }
    }
  }

  /// Leave `file` without an access list.
  pub(super) fn remove(file: &File) -> Result<()> {
    // SAFETY: a live descriptor.
    match List::owned(unsafe { acl_get_fd_np(file.as_raw_fd(), ACL_TYPE_EXTENDED) }) {
      Ok(_) => {}
      // No list, or a file system that has none.
      Err(e) if matches!(e.raw_os_error(), Some(libc::ENOENT | libc::ENOTSUP | libc::EOPNOTSUPP)) => return Ok(()),
      Err(e) => return Err(e),
    }
    let empty = List::empty()?;
    // SAFETY: a live descriptor and a live list.
    check(unsafe { acl_set_fd_np(file.as_raw_fd(), empty.0.as_ptr(), ACL_TYPE_EXTENDED) })
  }
}

#[cfg(windows)]
mod windows {
  use std::fs::File;
  use std::io;
  use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
  use std::path::Path;
  use std::ptr::{null, null_mut};

  use windows_sys::Win32::Foundation::{LocalFree, ERROR_SUCCESS, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE};
  use windows_sys::Win32::Security::Authorization::{GetSecurityInfo, SetSecurityInfo, SE_FILE_OBJECT};
  use windows_sys::Win32::Security::{
    AddAccessAllowedAce, EqualSid, GetLengthSid, GetTokenInformation, InitializeAcl, InitializeSecurityDescriptor,
    SetSecurityDescriptorControl, SetSecurityDescriptorDacl, TokenOwner, TokenUser, ACCESS_ALLOWED_ACE, ACL,
    ACL_REVISION, DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION,
    PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES, SECURITY_DESCRIPTOR, SE_DACL_PROTECTED, TOKEN_INFORMATION_CLASS,
    TOKEN_OWNER, TOKEN_QUERY, TOKEN_USER,
  };
  use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, GetFileType, GetVolumeInformationByHandleW, CREATE_NEW, FILE_ALL_ACCESS, FILE_ATTRIBUTE_NORMAL,
    FILE_CREATION_DISPOSITION, FILE_FLAGS_AND_ATTRIBUTES, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE,
    FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_TYPE_DISK, OPEN_EXISTING, READ_CONTROL, WRITE_DAC,
  };
  use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

  use crate::file_replace::windows::verbatim;

  /// The one revision of a security descriptor (winnt.h of the Windows SDK;
  /// windows-sys has it in a feature this crate does not use).
  const SECURITY_DESCRIPTOR_REVISION: u32 = 1;

  /// The flag of a file system that keeps access lists (winnt.h too).
  const FILE_PERSISTENT_ACLS: u32 = 0x8;

  /// A call that answers zero for a failure.
  fn check(ok: i32) -> io::Result<()> {
    match ok {
      0 => Err(io::Error::last_os_error()),
      _ => Ok(()),
    }
  }

  /// The size of a `T`, as the calls take it.
  const fn size<T>() -> u32 {
    size_of::<T>() as u32
  }

  /// The SID in the answer of this process's token to `class`, which is a
  /// struct that starts with the pointer to it (TOKEN_USER, TOKEN_OWNER).
  struct TokenSid {
    /// The struct and the SID it points to; u64 words align it for a
    /// pointer. The pointer stays good when this moves: the buffer is on
    /// the heap.
    _answer: Vec<u64>,
    sid: PSID,
  }

  impl TokenSid {
    fn of(class: TOKEN_INFORMATION_CLASS) -> io::Result<TokenSid> {
      let mut token: HANDLE = null_mut();
      // SAFETY: the pseudo handle of this process and an out pointer to a
      // local.
      check(unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) })?;
      // SAFETY: a handle the call just returned, owned by nothing else.
      let token = unsafe { OwnedHandle::from_raw_handle(token as _) };

      let mut needed = 0;
      // SAFETY: a live token, and no buffer of size zero: the call fails and
      // writes the size it needs to a local. When it fails otherwise, the
      // size stays zero and the call below fails too.
      unsafe { GetTokenInformation(token.as_raw_handle() as HANDLE, class, null_mut(), 0, &mut needed) };
      let mut answer = vec![0u64; (needed as usize).div_ceil(size_of::<u64>())];
      // SAFETY: a live token and a buffer of at least `needed` bytes.
      check(unsafe {
        GetTokenInformation(token.as_raw_handle() as HANDLE, class, answer.as_mut_ptr().cast(), needed, &mut needed)
      })?;
      const { assert!(std::mem::offset_of!(TOKEN_USER, User.Sid) == 0) };
      const { assert!(std::mem::offset_of!(TOKEN_OWNER, Owner) == 0) };
      // SAFETY: the call filled `answer` with the struct of `class`, which
      // starts with a pointer to a SID in the same buffer.
      let sid = unsafe { answer.as_ptr().cast::<PSID>().read() };
      Ok(TokenSid { _answer: answer, sid })
    }
  }

  /// Whom a private file has to belong to: the user, or what this process's
  /// files belong to by default (the group of administrators in an elevated
  /// process).
  pub(crate) struct Owner(Vec<TokenSid>);

  impl Owner {
    pub(super) fn this_process() -> io::Result<Owner> {
      Ok(Owner(vec![TokenSid::of(TokenUser)?, TokenSid::of(TokenOwner)?]))
    }

    /// Nobody this process runs as: each of its files is another user's.
    #[cfg(test)]
    pub(crate) fn another() -> Owner {
      Owner(Vec::new())
    }

    pub(crate) fn owns(&self, file: &File) -> io::Result<bool> {
      let (mut owner, mut descriptor): (PSID, PSECURITY_DESCRIPTOR) = (null_mut(), null_mut());
      // SAFETY: a live handle with READ_CONTROL and out pointers to locals.
      let read = unsafe {
        GetSecurityInfo(
          file.as_raw_handle() as HANDLE,
          SE_FILE_OBJECT,
          OWNER_SECURITY_INFORMATION,
          &mut owner,
          null_mut(),
          null_mut(),
          null_mut(),
          &mut descriptor,
        )
      };
      if read != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(read as i32));
      }
      // SAFETY: valid SIDs; `owner` lies in `descriptor`, freed after the
      // last use.
      let owns = !owner.is_null() && self.0.iter().any(|ours| unsafe { EqualSid(owner, ours.sid) } != 0);
      // SAFETY: what the call allocated, freed once.
      unsafe { LocalFree(descriptor) };
      Ok(owns)
    }
  }

  /// An access list with one entry: full access for the user this process
  /// runs as. The user and not the "owner rights" name: the owner of a file
  /// that an elevated process makes is the group of administrators. In u32
  /// words, the alignment an `ACL` asks for.
  struct UserOnly(Vec<u32>);

  impl UserOnly {
    fn new() -> io::Result<UserOnly> {
      let user = TokenSid::of(TokenUser)?;
      // The entry struct ends in the first u32 of the SID, which the SID's
      // own length counts too.
      // SAFETY: a valid SID.
      let entry = size::<ACCESS_ALLOWED_ACE>() - size::<u32>() + unsafe { GetLengthSid(user.sid) };
      let mut acl = vec![0u32; (size::<ACL>() + entry).div_ceil(size::<u32>()) as usize];
      let acl_bytes = acl.len() as u32 * size::<u32>();
      // SAFETY: a buffer of `acl_bytes` bytes, aligned for an ACL and with
      // room for the header and the one entry, and a valid SID.
      unsafe {
        check(InitializeAcl(acl.as_mut_ptr().cast(), acl_bytes, ACL_REVISION))?;
        check(AddAccessAllowedAce(acl.as_mut_ptr().cast(), ACL_REVISION, FILE_ALL_ACCESS, user.sid))?;
      }
      Ok(UserOnly(acl))
    }

    fn as_ptr(&self) -> *const ACL {
      self.0.as_ptr().cast()
    }
  }

  /// Open for writing, with the rights to read the owner and to set the
  /// access list. The sharing is that of `std::fs`.
  fn open(
    path: &Path,
    attributes: Option<&SECURITY_ATTRIBUTES>,
    how: FILE_CREATION_DISPOSITION,
    flags: FILE_FLAGS_AND_ATTRIBUTES,
  ) -> io::Result<File> {
    // `absolute` refuses a path with a NUL in it.
    let name: Vec<u16> = verbatim(&std::path::absolute(path)?).into_iter().chain([0]).collect();
    // SAFETY: a NUL-terminated name, and attributes (or none) whose
    // descriptor and list their caller keeps past the call.
    let handle = unsafe {
      CreateFileW(
        name.as_ptr(),
        GENERIC_WRITE | READ_CONTROL | WRITE_DAC,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        attributes.map_or(null(), |a| a),
        how,
        FILE_ATTRIBUTE_NORMAL | flags,
        null_mut(),
      )
    };
    if handle == INVALID_HANDLE_VALUE {
      return Err(io::Error::last_os_error());
    }
    // SAFETY: a valid handle the call just returned, owned by nothing else.
    Ok(unsafe { File::from_raw_handle(handle as _) })
  }

  /// The access list is on the file from the start.
  pub(super) fn create_new(path: &Path) -> io::Result<File> {
    let access = UserOnly::new()?;
    let mut descriptor = SECURITY_DESCRIPTOR::default();
    let descriptor: PSECURITY_DESCRIPTOR = (&raw mut descriptor).cast();
    // SAFETY: `descriptor` points to a local of the descriptor's size, and
    // `access`, which it refers to, outlives it. Protected: the list takes
    // no entry from the folder.
    unsafe {
      check(InitializeSecurityDescriptor(descriptor, SECURITY_DESCRIPTOR_REVISION))?;
      check(SetSecurityDescriptorDacl(descriptor, 1, access.as_ptr(), 0))?;
      check(SetSecurityDescriptorControl(descriptor, SE_DACL_PROTECTED, SE_DACL_PROTECTED))?;
    }
    let attributes = SECURITY_ATTRIBUTES {
      nLength: size::<SECURITY_ATTRIBUTES>(),
      lpSecurityDescriptor: descriptor,
      bInheritHandle: 0,
    };
    // A symlink at `path` is itself what is there, not the file it leads to.
    open(path, Some(&attributes), CREATE_NEW, FILE_FLAG_OPEN_REPARSE_POINT)
  }

  pub(super) fn open_existing(path: &Path) -> io::Result<File> {
    open(path, None, OPEN_EXISTING, 0)
  }

  /// A file on a disk; an open like this one does not open a folder.
  pub(super) fn is_regular(file: &File) -> io::Result<bool> {
    // SAFETY: a live handle.
    Ok(unsafe { GetFileType(file.as_raw_handle() as HANDLE) } == FILE_TYPE_DISK)
  }

  /// Whether the file system `file` is on keeps access lists.
  pub(super) fn check_keeps_permissions(file: &File) -> io::Result<()> {
    let mut flags = 0;
    // SAFETY: a live handle and an out pointer to a local; the other
    // answers are not asked for.
    check(unsafe {
      GetVolumeInformationByHandleW(
        file.as_raw_handle() as HANDLE,
        null_mut(),
        0,
        null_mut(),
        null_mut(),
        &mut flags,
        null_mut(),
        0,
      )
    })?;
    match flags & FILE_PERSISTENT_ACLS {
      0 => Err(super::keeps_no_permissions()),
      _ => Ok(()),
    }
  }

  /// Give the open file the access list for this user alone.
  pub(super) fn keep_private(file: &File) -> io::Result<()> {
    check_keeps_permissions(file)?;
    let access = UserOnly::new()?;
    // SAFETY: a live handle with WRITE_DAC, and a valid list.
    let set = unsafe {
      SetSecurityInfo(
        file.as_raw_handle() as HANDLE,
        SE_FILE_OBJECT,
        DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
        null_mut(),
        null_mut(),
        access.as_ptr(),
        null(),
      )
    };
    match set {
      ERROR_SUCCESS => Ok(()),
      code => Err(io::Error::from_raw_os_error(code as i32)),
    }
  }
}
