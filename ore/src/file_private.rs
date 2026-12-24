//! A file only its owner reads: a private key, a token. On unix the file
//! is created with the owner-only mode, and an existing file is set to it
//! before the content goes in, so the content is at no moment readable by
//! another user (a write followed by a `chmod` leaves it readable in
//! between, under the usual umask). Windows has no mode: the file takes
//! the access list of its folder, so the privacy there is the folder's;
//! keep such a file in a folder of the user's own (the app's pref dir).

use std::path::Path;

/// Read and write for the owner, nothing for the group and the others.
#[cfg(unix)]
const OWNER_ONLY_MODE: u32 = 0o600;

/// Write `bytes` to `path` as a file only its owner reads (see the module
/// doc for what that is on each platform), replacing what was there;
/// blocking. The error is the open's, the mode change's or the write's.
pub fn write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
  #[cfg(unix)]
  {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let mut file =
      std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(OWNER_ONLY_MODE).open(path)?;
    // `mode` holds for a file this open created; one that was there keeps
    // its own, so it is narrowed before the content is written.
    file.set_permissions(std::fs::Permissions::from_mode(OWNER_ONLY_MODE))?;
    file.write_all(bytes)
  }
  #[cfg(not(unix))]
  std::fs::write(path, bytes)
}
