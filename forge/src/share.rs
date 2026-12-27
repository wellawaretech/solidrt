//! The portable half of a share: a file the share sheet hands out needs a
//! location, so a shared `File` with none (bytes in memory, a slice, a
//! join of parts) is written first to a file of its own in the app's cache
//! folder. The sheet itself (`ore::share`) takes the locations.
//!
//! The staged files of a share go in a folder of their own,
//! `<cache>/solidrt-share/<n>/<i>/<name>`: `n` counts the shares that
//! staged, `i` is the file's place in the share, so two files of one name
//! do not collide. The runtime owns `solidrt-share` and removes only the
//! numbered folders in it. A share target reads a file when it likes (a
//! messenger uploads in the background), so a share's files stay after
//! it settles: staging a share removes the folders of every share but the
//! one before it, and a share the sheet did not take (cancelled, failed)
//! removes its own folder (`discard`), so the one before it stays the
//! newest. At most two shares' files are held, each share within its cap.

use std::path::{Path, PathBuf};

use crate::blob::{Blob, BlobError};
use crate::fs::WriteOptions;

/// The folder under the app's cache folder that holds the staged files,
/// owned by the runtime.
pub const SHARE_STAGING_DIR: &str = "solidrt-share";

/// The most bytes one share writes to staged files: a share whose files
/// to stage are larger is refused before a byte is written. Not a cap on
/// a file that has a location: that is shared as it is.
pub const SHARE_STAGING_MAX_BYTES: u64 = 256 * 1024 * 1024;

/// The longest staged file name, in bytes of UTF-8 (one more for the `_`
/// before a Windows device name): below the 255 bytes every file system
/// here allows, with room for the folders a target may add.
pub const SHARE_NAME_MAX_BYTES: usize = 200;

/// The staged name of a file whose name leaves nothing usable.
const FALLBACK_NAME: &str = "file";

/// The names Windows keeps for devices, whatever the case and the
/// extension: a file of one of them cannot be made there. The ports with a
/// superscript digit (`COM\u{b9}`) are devices too.
const WINDOWS_DEVICE_NAMES: &[&str] = &[
  "CON",
  "PRN",
  "AUX",
  "NUL",
  "CONIN$",
  "CONOUT$",
  "COM1",
  "COM2",
  "COM3",
  "COM4",
  "COM5",
  "COM6",
  "COM7",
  "COM8",
  "COM9",
  "COM\u{b9}",
  "COM\u{b2}",
  "COM\u{b3}",
  "LPT1",
  "LPT2",
  "LPT3",
  "LPT4",
  "LPT5",
  "LPT6",
  "LPT7",
  "LPT8",
  "LPT9",
  "LPT\u{b9}",
  "LPT\u{b2}",
  "LPT\u{b3}",
];

/// One file to stage: its bytes and the name the target sees.
pub struct Staged {
  pub blob: Blob,
  pub name: String,
}

/// The files of one share, written: their locations, in order, and the
/// share's folder, for `discard`.
#[derive(Debug)]
pub struct Staging {
  pub locations: Vec<String>,
  pub folder: PathBuf,
}

/// Why staging failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StageError {
  /// The files to stage are larger than the cap: `total` bytes over `max`.
  TooLarge { total: u64, max: u64 },
  /// A file's bytes cannot be read (a file part that changed).
  Blob(BlobError),
  /// The staged file cannot be written.
  Io(String),
}

impl std::fmt::Display for StageError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      StageError::TooLarge { total, max } => write!(
        f,
        "the files to write for a share are {total} bytes, over the SHARE_STAGING_MAX_BYTES limit of {max} bytes"
      ),
      StageError::Blob(error) => write!(f, "{error}"),
      StageError::Io(message) => f.write_str(message),
    }
  }
}

// One staging at a time in the process: the isolates of an app share its
// cache folder, and two stagings would remove each other's files.
static STAGING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Write `files` into a new folder under `<cache_dir>/solidrt-share`,
/// after removing the folders of every earlier share but the last one.
/// Nothing is written or removed when the files are larger than
/// `max_bytes` together. A staging that fails midway (a file that changed,
/// a full disk) removes its own folder before it answers, so the share
/// before it stays the newest one kept.
pub async fn stage(cache_dir: &Path, files: Vec<Staged>, max_bytes: u64) -> Result<Staging, StageError> {
  let total = files.iter().map(|file| file.blob.size()).sum::<u64>();
  if total > max_bytes {
    return Err(StageError::TooLarge { total, max: max_bytes });
  }
  let _staging = STAGING.lock().await;
  let root = cache_dir.join(SHARE_STAGING_DIR);
  let folder = root.join(next_share(&root).await.to_string());
  match write_files(&folder, &files).await {
    Ok(locations) => Ok(Staging { locations, folder }),
    Err(error) => {
      remove(&folder).await;
      Err(error)
    }
  }
}

/// Write `files` into `folder`, each in a folder of its own: their
/// locations, in order.
async fn write_files(folder: &Path, files: &[Staged]) -> Result<Vec<String>, StageError> {
  let mut locations = Vec::with_capacity(files.len());
  for (i, file) in files.iter().enumerate() {
    let dir = folder.join(i.to_string());
    tokio::fs::create_dir_all(&dir).await.map_err(|e| StageError::Io(format!("{}: {e}", dir.display())))?;
    let path = dir.join(safe_name(&file.name)).to_string_lossy().into_owned();
    crate::fs::write_blob(&path, &file.blob, WriteOptions::default()).await.map_err(|e| match BlobError::of(&e) {
      BlobError::NotReadable(message) => StageError::Blob(BlobError::NotReadable(message)),
      BlobError::Io(message) => StageError::Io(message),
    })?;
    locations.push(path);
  }
  Ok(locations)
}

/// Remove the folder of a share the sheet did not take: its files are of
/// no use, and the share before it stays the newest one kept.
pub async fn discard(folder: &Path) {
  let _staging = STAGING.lock().await;
  remove(folder).await;
}

/// The number of the next share under `root`, one past the highest there;
/// every numbered folder but the highest is removed on the way. Anything
/// else in `root` is left alone.
async fn next_share(root: &Path) -> u64 {
  let mut shares: Vec<(u64, PathBuf)> = Vec::new();
  if let Ok(mut entries) = tokio::fs::read_dir(root).await {
    while let Ok(Some(entry)) = entries.next_entry().await {
      if let Some(n) = entry.file_name().to_str().and_then(|name| name.parse::<u64>().ok()) {
        shares.push((n, entry.path()));
      }
    }
  }
  shares.sort_by_key(|(n, _)| *n);
  let last = shares.pop();
  for (_, path) in shares {
    remove(&path).await;
  }
  last.map_or(0, |(n, _)| n.saturating_add(1))
}

/// Remove a share's folder and what it holds; a failure leaves it (the
/// next staging tries again).
async fn remove(path: &Path) {
  match tokio::fs::remove_dir_all(path).await {
    Ok(()) => {}
    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
    Err(e) => log::warn!("[share] cannot remove the staged {}: {e}", path.display()),
  }
}

/// `name` as one file name on every platform: the characters a path or a
/// platform reserves (a separator, a NUL, a control character, Windows'
/// `<>:"|?*`) replaced by `_`; trailing dots and spaces (which Windows
/// drops) removed; at most `SHARE_NAME_MAX_BYTES` bytes, cut at a character
/// boundary with the extension kept; a Windows device name (`CON`,
/// `com1.txt`) with a `_` before it; and a name that leaves nothing as
/// "file".
pub fn safe_name(name: &str) -> String {
  let replaced: String = name
    .chars()
    .map(|c| match c {
      '/' | '\\' | '<' | '>' | ':' | '"' | '|' | '?' | '*' => '_',
      c if c.is_control() => '_',
      c => c,
    })
    .collect();
  let name = shorten(trim_end(&replaced));
  let name = match trim_end(&name) {
    "" | "." | ".." => FALLBACK_NAME.to_string(),
    name => name.to_string(),
  };
  let stem = name.split('.').next().unwrap_or_default().trim_end();
  match WINDOWS_DEVICE_NAMES.iter().any(|device| device.eq_ignore_ascii_case(stem)) {
    true => format!("_{name}"),
    false => name,
  }
}

/// `name` without its trailing dots and spaces.
fn trim_end(name: &str) -> &str {
  name.trim_end_matches(['.', ' '])
}

/// `name` within `SHARE_NAME_MAX_BYTES`: the part before the extension
/// cut at a character boundary, the extension kept when it fits with the
/// first character of that part before it; otherwise the whole name cut.
fn shorten(name: &str) -> String {
  if name.len() <= SHARE_NAME_MAX_BYTES {
    return name.to_string();
  }
  let first = name.chars().next().map_or(0, char::len_utf8);
  let (stem, extension) = match name.rfind('.') {
    Some(dot) if dot > 0 && name.len() - dot + first <= SHARE_NAME_MAX_BYTES => name.split_at(dot),
    _ => (name, ""),
  };
  let mut end = SHARE_NAME_MAX_BYTES - extension.len();
  while !stem.is_char_boundary(end) {
    end -= 1;
  }
  format!("{}{extension}", &stem[..end])
}

/// The MIME type a sheet is given for a File of `blob_type`: its essence
/// (`image/png` of `image/png;q=1`), "" when it is no MIME type.
pub fn sheet_type(blob_type: &str) -> String {
  crate::mime::parse(blob_type).map(|mime| mime.essence().to_string()).unwrap_or_default()
}
