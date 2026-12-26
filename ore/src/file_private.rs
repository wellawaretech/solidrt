//! A file only its owner reads: a private key, a token. A new file is
//! private from the moment it exists, and an existing one is made private
//! before it is cut and the content goes in (a write followed by a `chmod`
//! leaves it readable in between, under the usual umask). When it cannot be
//! made private, the open fails: an existing file keeps its content, and a
//! new one can stay behind, empty. A file system that keeps no permissions
//! (FAT, some mounts and shares) can answer that it set them, so the open
//! asks what it keeps.
//!
//! What private is, per platform:
//!
//! - unix: the mode 0600.
//! - Windows: an access list with one entry, full access for the user this
//!   process runs as, that takes nothing from its folder. An administrator
//!   can still take the file over, as root can on unix.
//!
//! A program that had an existing file open before keeps its access: the
//! system checks it at the open. A new file, renamed over the old one
//! (`file_replace`), has no such reader.

use std::fs::File;
use std::io::Write;
use std::path::Path;

/// Read and write for the owner, nothing for the group and the others.
#[cfg(unix)]
const OWNER_ONLY_MODE: u32 = 0o600;

/// The bits of a mode that are for the group and the others.
#[cfg(unix)]
const OTHERS_MODE: u32 = 0o077;

const KEEPS_NO_PERMISSIONS: &str = "the file system keeps no permissions, so the file cannot be private";

/// Open the file at `path` for writing, empty and private (see the module
/// doc for what that is on each platform), creating it if missing; blocking.
pub fn open(path: &Path) -> std::io::Result<File> {
  #[cfg(unix)]
  {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let file = std::fs::OpenOptions::new().write(true).create(true).truncate(false).mode(OWNER_ONLY_MODE).open(path)?;
    // `mode` holds for a file this open created; one that was there keeps
    // its own, so it is narrowed here, before it is cut.
    file.set_permissions(std::fs::Permissions::from_mode(OWNER_ONLY_MODE))?;
    if file.metadata()?.permissions().mode() & OTHERS_MODE != 0 {
      return Err(std::io::Error::new(std::io::ErrorKind::Unsupported, KEEPS_NO_PERMISSIONS));
    }
    file.set_len(0)?;
    Ok(file)
  }
  #[cfg(windows)]
  windows::open(path)
}

/// Write `bytes` to `path` as a private file (`open`), replacing what was
/// there; blocking.
pub fn write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
  open(path)?.write_all(bytes)
}

#[cfg(windows)]
mod windows {
  use std::fs::File;
  use std::io;
  use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
  use std::path::Path;
  use std::ptr::{null, null_mut};

  use windows_sys::Win32::Foundation::{ERROR_SUCCESS, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE};
  use windows_sys::Win32::Security::Authorization::{SetSecurityInfo, SE_FILE_OBJECT};
  use windows_sys::Win32::Security::{
    AddAccessAllowedAce, GetLengthSid, GetTokenInformation, InitializeAcl, InitializeSecurityDescriptor,
    SetSecurityDescriptorControl, SetSecurityDescriptorDacl, TokenUser, ACCESS_ALLOWED_ACE, ACL, ACL_REVISION,
    DACL_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES,
    SECURITY_DESCRIPTOR, SE_DACL_PROTECTED, TOKEN_QUERY, TOKEN_USER,
  };
  use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, GetVolumeInformationByHandleW, FILE_ALL_ACCESS, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_DELETE,
    FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_ALWAYS, WRITE_DAC,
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

  /// An access list with one entry: full access for the user this process
  /// runs as. The user and not the "owner rights" name: the owner of a file
  /// that an elevated process makes is the group of administrators. In u32
  /// words, the alignment an `ACL` asks for.
  struct UserOnly(Vec<u32>);

  impl UserOnly {
    fn new() -> io::Result<UserOnly> {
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
      unsafe { GetTokenInformation(token.as_raw_handle() as HANDLE, TokenUser, null_mut(), 0, &mut needed) };
      // u64 words, so the buffer is aligned for TOKEN_USER (a pointer).
      let mut user = vec![0u64; (needed as usize).div_ceil(size_of::<u64>())];
      // SAFETY: a live token and a buffer of at least `needed` bytes.
      check(unsafe {
        GetTokenInformation(token.as_raw_handle() as HANDLE, TokenUser, user.as_mut_ptr().cast(), needed, &mut needed)
      })?;
      // SAFETY: the call filled `user` with a TOKEN_USER, whose SID lies in
      // the same buffer; `user` lives to the end of this function.
      let sid = unsafe { (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid };

      // The entry struct ends in the first u32 of the SID, which the SID's
      // own length counts too.
      // SAFETY: a valid SID.
      let entry = size::<ACCESS_ALLOWED_ACE>() - size::<u32>() + unsafe { GetLengthSid(sid) };
      let mut acl = vec![0u32; (size::<ACL>() + entry).div_ceil(size::<u32>()) as usize];
      let acl_bytes = acl.len() as u32 * size::<u32>();
      // SAFETY: a buffer of `acl_bytes` bytes, aligned for an ACL and with
      // room for the header and the one entry, and a valid SID.
      unsafe {
        check(InitializeAcl(acl.as_mut_ptr().cast(), acl_bytes, ACL_REVISION))?;
        check(AddAccessAllowedAce(acl.as_mut_ptr().cast(), ACL_REVISION, FILE_ALL_ACCESS, sid))?;
      }
      Ok(UserOnly(acl))
    }

    fn as_ptr(&self) -> *const ACL {
      self.0.as_ptr().cast()
    }
  }

  /// Whether the file system `file` is on keeps access lists.
  fn keeps_access_lists(file: &File) -> io::Result<bool> {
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
    Ok(flags & FILE_PERSISTENT_ACLS != 0)
  }

  pub(super) fn open(path: &Path) -> io::Result<File> {
    let access = UserOnly::new()?;
    // `absolute` refuses a path with a NUL in it.
    let name: Vec<u16> = verbatim(&std::path::absolute(path)?).into_iter().chain([0]).collect();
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
    // SAFETY: a NUL-terminated name, and attributes whose descriptor and
    // list live past the call. The sharing is that of `std::fs`.
    let handle = unsafe {
      CreateFileW(
        name.as_ptr(),
        GENERIC_WRITE | WRITE_DAC,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        &attributes,
        OPEN_ALWAYS,
        FILE_ATTRIBUTE_NORMAL,
        null_mut(),
      )
    };
    if handle == INVALID_HANDLE_VALUE {
      return Err(io::Error::last_os_error());
    }
    // SAFETY: a valid handle the call just returned, owned by nothing else.
    let file = unsafe { File::from_raw_handle(handle as _) };
    if !keeps_access_lists(&file)? {
      return Err(io::Error::new(io::ErrorKind::Unsupported, super::KEEPS_NO_PERMISSIONS));
    }
    // The descriptor holds for a file this open created; one that was there
    // keeps its own list, so it gets this one here, before it is cut.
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
    if set != ERROR_SUCCESS {
      return Err(io::Error::from_raw_os_error(set as i32));
    }
    file.set_len(0)?;
    Ok(file)
  }
}
