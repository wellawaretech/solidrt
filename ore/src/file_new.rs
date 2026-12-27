//! Making a file that was not there, and taking it back when the work on it
//! fails: `create` never opens what is at the path already, and the
//! `NewFile` beside the file removes it on drop, unless the maker keeps it.
//! `create_beside` finds a name of its own, for a temporary.

use std::fs::{File, OpenOptions};
use std::io::{Error, ErrorKind, Result};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::file_id::{self, FileId};

/// A file its maker has not kept yet: removed on drop. Only while the path
/// still names that file: another one renamed over it since is somebody
/// else's, and stays. Two things cannot be told apart from it: a file that
/// takes the path between the look and the removal, and, once the made file
/// is gone and closed, a later one that the system gave the same number.
/// So drop this before the open file where the two live together.
#[derive(Debug)]
pub struct NewFile {
  path: PathBuf,
  /// None when the system did not say: then nothing is removed.
  id: Option<FileId>,
  kept: bool,
}

impl NewFile {
  /// For `file`, which the caller just made at `path`.
  pub(crate) fn new(path: &Path, file: &File) -> NewFile {
    NewFile { path: path.to_path_buf(), id: file_id::of_open(file), kept: false }
  }

  /// Where the file was made.
  pub fn path(&self) -> &Path {
    &self.path
  }

  /// The file stays.
  pub fn keep(mut self) {
    self.kept = true;
  }
}

impl Drop for NewFile {
  fn drop(&mut self) {
    if !self.kept && self.id.is_some() && file_id::of_entry(&self.path) == self.id {
      let _ = std::fs::remove_file(&self.path);
    }
  }
}

/// Make the file at `path` and open it for writing; blocking.
/// `AlreadyExists` when anything is at `path`: a file, a folder, a symlink,
/// whatever it leads to.
pub fn create(path: &Path) -> Result<(NewFile, File)> {
  let file = OpenOptions::new().write(true).create_new(true).open(path).map_err(|e| taken(path, e))?;
  Ok((NewFile::new(path, &file), file))
}

/// Tells the temporaries of this process apart: two writers of one target
/// must not share one.
static BESIDE_SEQ: AtomicU64 = AtomicU64::new(0);

/// The most names `create_beside` tries. A name is free unless something
/// else made a file there (a crashed process with the same id left one, or
/// another user guessed it), so a few are plenty.
pub const MAX_BESIDE_NAMES: usize = 32;

/// Make a temporary in the folder of `target` with `make` (`create`, or
/// `file_private::create_new`), at a name nothing has: whatever is there, a
/// symlink too, is not to be followed, cut or removed; blocking. The name is
/// `.<name of target>.<process id>.<number>.tmp`.
pub fn create_beside(target: &Path, make: impl Fn(&Path) -> Result<(NewFile, File)>) -> Result<(NewFile, File)> {
  let dir = target.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
  let name = target.file_name().map(|n| n.to_string_lossy()).ok_or_else(|| Error::other("not a file path"))?;
  for _ in 0..MAX_BESIDE_NAMES {
    let number = BESIDE_SEQ.fetch_add(1, Ordering::Relaxed);
    match make(&dir.join(format!(".{name}.{}.{number}.tmp", std::process::id()))) {
      Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
      made => return made,
    }
  }
  let text = format!("every name tried for the temporary file is taken ({MAX_BESIDE_NAMES})");
  Err(Error::new(ErrorKind::AlreadyExists, text))
}

/// The error of a create-new open at `path`: Windows refuses the access to a
/// folder or a junction that is there, in place of saying that it is.
pub(crate) fn taken(path: &Path, error: Error) -> Error {
  if error.kind() == ErrorKind::PermissionDenied && std::fs::symlink_metadata(path).is_ok() {
    return Error::new(ErrorKind::AlreadyExists, error);
  }
  error
}
