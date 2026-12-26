//! The identity of a file: what tells two paths that name one file (a hard
//! link, a symlink, `a/../b`) from two files. On unix the device and inode
//! the OS reports for the file a path leads to; on Windows the volume serial
//! number and the file index (`GetFileInformationByHandle`), which a hard
//! link, a `subst` drive and a UNC spelling of the path share.

use std::fs::File;
use std::path::Path;

/// One file's identity: equal for every path that names that file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileId(Inner);

#[derive(Clone, Debug, PartialEq, Eq)]
enum Inner {
  #[cfg(unix)]
  Inode { dev: u64, ino: u64 },
  #[cfg(windows)]
  Index { volume: u32, index: u64 },
}

/// The identity of the file at `path` (a symlink followed); `None` when it
/// cannot be read (a missing file). Blocking: a stat, or on Windows an open
/// of the file.
pub fn of(path: &Path) -> Option<FileId> {
  #[cfg(unix)]
  return Some(inode(&std::fs::metadata(path).ok()?));
  #[cfg(windows)]
  return of_open(&open_for_identity(path, 0)?);
}

/// As `of`, of what is at `path` itself: a symlink is not followed.
pub fn of_entry(path: &Path) -> Option<FileId> {
  #[cfg(unix)]
  return Some(inode(&std::fs::symlink_metadata(path).ok()?));
  #[cfg(windows)]
  return of_open(&open_for_identity(path, windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT)?);
}

/// The identity of an open file, whatever is at its path by now.
pub fn of_open(file: &File) -> Option<FileId> {
  #[cfg(unix)]
  return Some(inode(&file.metadata().ok()?));
  #[cfg(windows)]
  {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION};
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the handle is `file`'s, open for the whole call, and `info` is
    // a writable BY_HANDLE_FILE_INFORMATION the call fills.
    let read = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) };
    if read == 0 {
      return None;
    }
    let index = (u64::from(info.nFileIndexHigh) << u32::BITS) | u64::from(info.nFileIndexLow);
    Some(FileId(Inner::Index { volume: info.dwVolumeSerialNumber, index }))
  }
}

#[cfg(unix)]
fn inode(meta: &std::fs::Metadata) -> FileId {
  use std::os::unix::fs::MetadataExt;
  FileId(Inner::Inode { dev: meta.dev(), ino: meta.ino() })
}

/// What is at `path`, a folder too, opened for its attributes alone, so a
/// file opened elsewhere without sharing is still reached. `flags` are added
/// to the open's.
#[cfg(windows)]
fn open_for_identity(path: &Path, flags: u32) -> Option<File> {
  use std::os::windows::fs::OpenOptionsExt;
  use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_BACKUP_SEMANTICS;
  /// No read or write access.
  const NO_ACCESS: u32 = 0;
  // Backup semantics open a folder.
  let flags = FILE_FLAG_BACKUP_SEMANTICS | flags;
  std::fs::OpenOptions::new().access_mode(NO_ACCESS).custom_flags(flags).open(path).ok()
}
