//! Making a file that was not there, and taking it back when the work on it
//! fails: `create` never opens what is at the path already, and the
//! `NewFile` beside the file removes it on drop, unless the maker keeps it.

use std::fs::{File, OpenOptions};
use std::io::{Error, ErrorKind, Result};
use std::path::{Path, PathBuf};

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

/// The error of a create-new open at `path`: Windows refuses the access to a
/// folder or a junction that is there, in place of saying that it is.
pub(crate) fn taken(path: &Path, error: Error) -> Error {
  if error.kind() == ErrorKind::PermissionDenied && std::fs::symlink_metadata(path).is_ok() {
    return Error::new(ErrorKind::AlreadyExists, error);
  }
  error
}
