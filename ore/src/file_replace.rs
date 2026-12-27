//! Replacing a file by a rename: `from` takes the place of `to`, and a
//! reader of `to` sees the old file or the new one, never a mix. A
//! read-only `to` is replaced on every platform, and a symlink at `to` is
//! replaced itself (the file it leads to is not touched), as the rename
//! does. On unix the rename asks the directory, not the file, so a
//! read-only file is replaced as any other. Windows refuses to rename over
//! a read-only file unless asked to ignore the flag, which Windows 10 1809
//! and later can (`FileRenameInfoEx`), in the one rename. Where the
//! system, the file system, a redirector or a driver cannot (it answers
//! that the parameter or the function is invalid, or that the request is
//! not supported), the flag is cleared just before the rename and set back
//! if the rename fails: there a crash between the two steps, or a second
//! writer between them, can leave the old file whole but writable.
//!
//! `write` is the whole of it for bytes in memory: a temporary beside the
//! file, then the rename.

use std::io::Write;
use std::path::Path;

use crate::file_new;

/// Write `bytes` to `to`, so that a reader, and a crash, sees the old file or
/// the new one; blocking. They go to a temporary beside `to` at a name that
/// nothing has (`file_new::create_beside`), which then takes its place
/// (`replace`): a symlink at `to` is replaced itself, and the permissions are
/// those of a new file. A failed write removes the temporary.
pub fn write(to: &Path, bytes: &[u8]) -> std::io::Result<()> {
  let (temp, mut file) = file_new::create_beside(to, file_new::create)?;
  if let Err(error) = file.write_all(bytes) {
    // While the file is still open, so no other file can have its number.
    drop(temp);
    return Err(error);
  }
  drop(file);
  replace(temp.path(), to)?;
  temp.keep();
  Ok(())
}

/// Rename `from` over `to`, replacing `to` when it exists (a read-only one
/// too); blocking. The new file has the attributes `from` had. The error is
/// the rename's, or where the flag is cleared by hand, the clearing's.
pub fn replace(from: &Path, to: &Path) -> std::io::Result<()> {
  #[cfg(windows)]
  {
    use windows_sys::Win32::Foundation::{ERROR_INVALID_FUNCTION, ERROR_INVALID_PARAMETER, ERROR_NOT_SUPPORTED};
    // What a system, a file system, a redirector or a driver that does not
    // know the one-call rename answers.
    let unsupported = |e: &std::io::Error| {
      [ERROR_INVALID_PARAMETER, ERROR_NOT_SUPPORTED, ERROR_INVALID_FUNCTION]
        .iter()
        .any(|&code| e.raw_os_error() == Some(code as i32))
    };
    match windows::rename_ignoring_read_only(from, to) {
      Err(e) if unsupported(&e) => windows::rename_clearing_read_only(from, to),
      other => other,
    }
  }
  #[cfg(not(windows))]
  {
    std::fs::rename(from, to)
  }
}

#[cfg(windows)]
pub(crate) mod windows {
  use std::os::windows::ffi::OsStrExt;
  use std::os::windows::fs::OpenOptionsExt;
  use std::os::windows::io::AsRawHandle;
  use std::path::Path;

  use windows_sys::Win32::Storage::FileSystem::{
    FileRenameInfoEx, SetFileInformationByHandle, DELETE, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_READ_ATTRIBUTES, FILE_RENAME_INFO, FILE_WRITE_ATTRIBUTES, SYNCHRONIZE,
  };

  // The `FILE_RENAME_INFO` flags of `FileRenameInfoEx` (winbase.h and
  // ntifs.h of the Windows SDK; windows-sys does not carry them).
  /// Replace an existing `to`.
  const FILE_RENAME_FLAG_REPLACE_IF_EXISTS: u32 = 0x1;
  /// The rename replaces `to` while it is open elsewhere, as on unix.
  const FILE_RENAME_FLAG_POSIX_SEMANTICS: u32 = 0x2;
  /// Replace a read-only `to` (Windows 10 1809 and later).
  const FILE_RENAME_FLAG_IGNORE_READONLY_ATTRIBUTE: u32 = 0x40;

  /// The rename in one call: `from` opened for deletion (the link itself
  /// when it is one) and renamed over `to` with the read-only flag ignored.
  pub(crate) fn rename_ignoring_read_only(from: &Path, to: &Path) -> std::io::Result<()> {
    let source = std::fs::OpenOptions::new()
      .access_mode(DELETE | SYNCHRONIZE)
      .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
      .open(from)?;
    let name = verbatim(&std::path::absolute(to)?);
    let name_bytes = name.len() * size_of::<u16>();
    let name_offset = std::mem::offset_of!(FILE_RENAME_INFO, FileName);
    // The name runs past the struct's one-element array, with a NUL after it.
    let size = name_offset + name_bytes + size_of::<u16>();
    // u64 words keep the buffer aligned for FILE_RENAME_INFO (pointers).
    let mut buffer = vec![0u64; size.div_ceil(size_of::<u64>())];
    let info = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    let flags = FILE_RENAME_FLAG_REPLACE_IF_EXISTS
      | FILE_RENAME_FLAG_POSIX_SEMANTICS
      | FILE_RENAME_FLAG_IGNORE_READONLY_ATTRIBUTE;
    let length = u32::try_from(name_bytes).map_err(|_| std::io::Error::other("path too long"))?;
    let size = u32::try_from(size).map_err(|_| std::io::Error::other("path too long"))?;
    // SAFETY: `buffer` is zeroed, aligned for FILE_RENAME_INFO and `size`
    // bytes long or more: the struct up to its name, the name and a NUL. The
    // writes stay inside it (the name from `name_offset`, which the struct's
    // own name array starts at). `source` is open for the whole call, with
    // the DELETE access a rename needs, and the call reads `size` bytes of
    // `buffer`.
    let renamed = unsafe {
      (*info).Anonymous.Flags = flags;
      (*info).RootDirectory = std::ptr::null_mut();
      (*info).FileNameLength = length;
      let to_name = info.cast::<u8>().add(name_offset).cast::<u16>();
      std::ptr::copy_nonoverlapping(name.as_ptr(), to_name, name.len());
      SetFileInformationByHandle(source.as_raw_handle(), FileRenameInfoEx, info.cast(), size)
    };
    match renamed {
      0 => Err(std::io::Error::last_os_error()),
      _ => Ok(()),
    }
  }

  /// The verbatim spelling (`\\?\`) of an absolute path, as wide
  /// characters, without a NUL at the end: a full path, as the rename takes
  /// it without a directory handle, and one past the classic length limit
  /// too.
  pub(crate) fn verbatim(path: &Path) -> Vec<u16> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    let text = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
    let starts = |prefix: &str| wide.starts_with(&text(prefix));
    if starts(r"\\?\") || starts(r"\\.\") {
      return wide;
    }
    match starts(r"\\") {
      // \\server\share becomes \\?\UNC\server\share.
      true => [text(r"\\?\UNC\"), wide[2..].to_vec()].concat(),
      false => [text(r"\\?\"), wide].concat(),
    }
  }

  /// The fallback: clear `to`'s read-only flag (its own, a link's too), the
  /// rename, and the flag set back when the rename failed.
  pub(crate) fn rename_clearing_read_only(from: &Path, to: &Path) -> std::io::Result<()> {
    let attributes = || {
      std::fs::OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(to)
    };
    let original = match attributes() {
      Ok(file) => Some(file.metadata()?.permissions()).filter(|p| p.readonly()),
      // Nothing at `to` (or nothing it lets us read): the rename answers.
      Err(_) => None,
    };
    let Some(original) = original else {
      return std::fs::rename(from, to);
    };
    let mut writable = original.clone();
    // This clears the read-only attribute and nothing else (the lint is about
    // unix modes, where it would make the file writable by all).
    #[allow(clippy::permissions_set_readonly_false)]
    writable.set_readonly(false);
    // Through a handle of `to` itself, so a link's own flag is the one set.
    attributes()?.set_permissions(writable)?;
    let renamed = std::fs::rename(from, to);
    if renamed.is_err() {
      // The rename left `to` as it was: give it its flag back.
      if let Ok(file) = attributes() {
        let _ = file.set_permissions(original);
      }
    }
    renamed
  }
}
