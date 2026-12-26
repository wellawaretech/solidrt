//! Engine-free filesystem core.
//!
//! The scripting-engine-independent half of `flux:fs` (the `file()`/`dir()`
//! references): the actual disk operations and the owned `StatInfo` result type.
//! It names no scripting-engine types; the marshalling layer (flux
//! `forge_plugins/file.rs` and `forge_plugins/dir.rs`) decodes JS args into
//! these calls, holds `PendingOps` around them, and encodes the results back
//! to JS.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::RwLock;

use ore::file_new::NewFile;
use ore::file_private::Opened;

use crate::blob::Blob;
use crate::seek::SeekableReader;
use crate::stream::ByteStream;
use crate::Value;

/// A file's metadata, as returned by `stat`. `file_type` is `"file"`,
/// `"directory"`, `"symlink"`, or `"other"`; `mtime_ms` is the modification time
/// in milliseconds since the Unix epoch, absent if the platform/file has none.
pub struct StatInfo {
  pub size: u64,
  pub file_type: &'static str,
  pub mtime_ms: Option<i64>,
}

/// `{ size, type, mtime? }`; `mtime` is omitted (not null) when the platform
/// has none.
impl From<StatInfo> for Value {
  fn from(s: StatInfo) -> Value {
    let mut m = vec![("size".to_string(), Value::from(s.size)), ("type".to_string(), Value::from(s.file_type))];
    if let Some(mtime) = s.mtime_ms {
      m.push(("mtime".to_string(), Value::from(mtime)));
    }
    Value::Map(m)
  }
}

/// One `read_dir` entry: the file name, its type string (`"file"`,
/// `"directory"`, ...) and the path that opens it (the directory's path
/// joined with the name; a document's own URI under a content provider,
/// where a join means nothing).
pub struct DirEntry {
  pub name: String,
  pub kind: &'static str,
  pub path: String,
}

impl From<DirEntry> for Value {
  fn from(e: DirEntry) -> Value {
    Value::map([("name", Value::from(e.name)), ("type", Value::from(e.kind)), ("path", Value::from(e.path))])
  }
}

/// Where an app's immutable assets live (okf/plans/client-storage-updates.md,
/// stage 3): a directory containing an `assets/` tree (an installed version
/// dir, a pack folder), or ranges inside a packed executable image (the
/// single-file trailer), read by offset without unpacking.
pub enum AssetsBase {
  Dir(PathBuf),
  Packed {
    exe: PathBuf,
    /// Manifest path -> (absolute file offset, length) in `exe`.
    index: HashMap<String, (u64, u64)>,
  },
}

// The assets mount: when set, relative paths under "assets/" and "isolates/"
// (the app's isolate bundles, delivered as manifest assets) resolve through
// the AssetsBase instead of the process cwd; the app's cwd stays its mutable
// data sandbox. Unset (plain scripts, dev proxy), paths resolve as-is.
static ASSETS_BASE: RwLock<Option<AssetsBase>> = RwLock::new(None);

/// Set or clear the assets mount.
pub fn set_assets_base(base: Option<AssetsBase>) {
  *ASSETS_BASE.write().expect("assets base lock") = base;
}

/// The manifest-delivered trees: `assets/` (the project's asset folder) and
/// `isolates/` (isolate bundles). Both are immutable and read through the
/// mount while one is set.
pub fn is_asset_path(path: &str) -> bool {
  ["assets", "isolates"].iter().any(|root| path == *root || path.starts_with(&format!("{root}/")))
}

// A mounted asset path resolves to a plain file, a byte range inside the
// packed executable, or nothing (a packed path the index does not know).
// Non-asset paths (and everything while unmounted) stay plain.
enum Resolved {
  Plain(PathBuf),
  Slice(PathBuf, u64, u64),
  Missing,
}

fn resolve(path: &str) -> Resolved {
  if is_asset_path(path) {
    match ASSETS_BASE.read().expect("assets base lock").as_ref() {
      Some(AssetsBase::Dir(base)) => return Resolved::Plain(base.join(path)),
      Some(AssetsBase::Packed { exe, index }) => {
        return match index.get(path) {
          Some(&(offset, len)) => Resolved::Slice(exe.clone(), offset, len),
          None => Resolved::Missing,
        }
      }
      None => {}
    }
  }
  Resolved::Plain(PathBuf::from(path))
}

/// How a document is opened through a content provider: for reading, for
/// writing from scratch (truncated), or for appending.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenMode {
  Read,
  Write,
  Append,
}

/// The scheme of a location a content provider resolves.
const CONTENT_SCHEME: &str = "content://";

/// Whether `path` is a content URI (Android's content providers, where a
/// file dialog answers with a `content://` URI) rather than a path. A
/// content URI resolves through the platform's ContentResolver (`content`):
/// opening yields a plain file on the provider's descriptor, so reads and
/// writes are ordinary from there; the rest is what a path has for free and
/// a URI does not: its name, its metadata, a folder's children (each with
/// the URI that opens it), its removal. What has no meaning on a URI
/// (rename, canonicalize, create a directory) errors as "not a path".
/// Everything in `content` is synchronous and may block on the provider (an
/// IPC per call); the async operations run it off the runtime's threads.
pub fn is_content_uri(path: &str) -> bool {
  path.starts_with(CONTENT_SCHEME)
}

// The content providers are ore's (`ore::content`, which answers an error
// off Android); this adapter maps its types onto forge's. ore's error is
// the reason alone, as an io::Error is: each call here puts the call and
// the URI in front of it, once, as forge's own errors on a path read.
mod content {
  use super::{DirEntry, OpenMode, StatInfo};
  use ore::content::{ContentKind, ContentMode};

  fn kind_name(kind: ContentKind) -> &'static str {
    match kind {
      ContentKind::File => "file",
      ContentKind::Directory => "directory",
    }
  }

  /// `<call> <uri>: <reason>`, the form of every error on a location.
  pub(super) fn failed(call: &str, uri: &str, reason: impl std::fmt::Display) -> String {
    format!("{call} {uri}: {reason}")
  }

  pub(super) fn open(uri: &str, mode: OpenMode) -> Result<std::fs::File, String> {
    let mode = match mode {
      OpenMode::Read => ContentMode::Read,
      OpenMode::Write => ContentMode::Write,
      OpenMode::Append => ContentMode::Append,
    };
    ore::content::open(uri, mode).map_err(|e| failed("open", uri, e))
  }

  fn stat_info(stat: ore::content::ContentStat) -> StatInfo {
    StatInfo { size: stat.size, file_type: kind_name(stat.kind), mtime_ms: stat.mtime_ms }
  }

  pub(super) fn stat(uri: &str) -> Result<StatInfo, String> {
    ore::content::stat(uri).map(stat_info).map_err(|e| failed("stat", uri, e))
  }

  /// The document's metadata, or none when there is no such document; an
  /// error is named for `call`, the operation it is part of.
  pub(super) fn find(uri: &str, call: &str) -> Result<Option<StatInfo>, String> {
    Ok(ore::content::find(uri).map_err(|e| failed(call, uri, e))?.map(stat_info))
  }

  pub(super) fn display_name(uri: &str) -> Result<String, String> {
    ore::content::display_name(uri).map_err(|e| failed("display name", uri, e))
  }

  pub(super) fn list(uri: &str) -> Result<Vec<DirEntry>, String> {
    Ok(
      ore::content::children(uri)
        .map_err(|e| failed("read dir", uri, e))?
        .into_iter()
        .map(|child| DirEntry { name: child.name, kind: kind_name(child.kind), path: child.uri })
        .collect(),
    )
  }

  /// Delete the document; an error is named for `call`, the operation it
  /// is part of.
  pub(super) fn remove(uri: &str, call: &str) -> Result<(), String> {
    ore::content::remove(uri).map_err(|e| failed(call, uri, e))
  }
}

// Run a content provider operation off the async runtime's threads (it
// blocks on the provider).
async fn with_content<T: Send + 'static>(op: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
  tokio::task::spawn_blocking(op).await.unwrap_or_else(|e| Err(format!("content provider call failed: {e}")))
}

fn read_all(mut file: std::fs::File, path: &str) -> Result<Vec<u8>, String> {
  let mut buf = Vec::new();
  file.read_to_end(&mut buf).map_err(|e| format!("read {path}: {e}"))?;
  Ok(buf)
}

fn write_all(mut file: std::fs::File, bytes: &[u8], path: &str, what: &str) -> Result<(), String> {
  use std::io::Write;
  file.write_all(bytes).and_then(|_| file.flush()).map_err(|e| format!("{what} {path}: {e}"))
}

fn not_a_path(path: &str, what: &str) -> String {
  format!("{what} {path}: not a path (a content URI has no file system location)")
}

/// Refuse mutation of mounted assets: an installed version is immutable, so
/// writes under `assets/` error while the mount is active.
fn check_writable(path: &str, what: &str) -> Result<(), String> {
  if is_asset_path(path) && ASSETS_BASE.read().expect("assets base lock").is_some() {
    return Err(format!("{what} {path}: assets are read-only"));
  }
  Ok(())
}

// Read `length` bytes at `offset` inside `file` (absolute offsets).
async fn read_slice(file: &PathBuf, offset: u64, length: u64, path: &str) -> Result<Vec<u8>, String> {
  use tokio::io::{AsyncReadExt, AsyncSeekExt};
  let err = |e| format!("read {path}: {e}");
  let mut f = tokio::fs::File::open(file).await.map_err(err)?;
  f.seek(std::io::SeekFrom::Start(offset)).await.map_err(err)?;
  let mut buf = vec![0u8; usize::try_from(length).map_err(|_| format!("read {path}: too large"))?];
  f.read_exact(&mut buf).await.map_err(err)?;
  Ok(buf)
}

fn missing(path: &str, what: &str) -> String {
  format!("{what} {path}: no such packed asset")
}

/// The name to show for a location: the file name of a path (the whole
/// string when it has none, a root). Sync: a handle carries it from
/// construction.
pub fn display_name(path: &str) -> String {
  if is_content_uri(path) {
    if let Ok(name) = content::display_name(path) {
      return name;
    }
  }
  Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.to_string())
}

/// Read a file's whole contents, blocking. For callers that hold no async
/// context (a module resolver called from a synchronous binding); everything
/// else uses `read`.
pub fn read_sync(path: &str) -> Result<Vec<u8>, String> {
  if is_content_uri(path) {
    return content::open(path, OpenMode::Read).and_then(|file| read_all(file, path));
  }
  match resolve(path) {
    Resolved::Plain(p) => std::fs::read(p).map_err(|e| format!("read {path}: {e}")),
    Resolved::Slice(file, offset, len) => {
      let err = |e| format!("read {path}: {e}");
      let mut f = std::fs::File::open(&file).map_err(err)?;
      f.seek(SeekFrom::Start(offset)).map_err(err)?;
      let mut buf = vec![0u8; usize::try_from(len).map_err(|_| format!("read {path}: too large"))?];
      f.read_exact(&mut buf).map_err(err)?;
      Ok(buf)
    }
    Resolved::Missing => Err(missing(path, "read")),
  }
}

/// Read a file's whole contents.
pub async fn read(path: &str) -> Result<Vec<u8>, String> {
  if is_content_uri(path) {
    let path = path.to_string();
    return with_content(move || content::open(&path, OpenMode::Read).and_then(|file| read_all(file, &path))).await;
  }
  match resolve(path) {
    Resolved::Plain(p) => tokio::fs::read(p).await.map_err(|e| format!("read {path}: {e}")),
    Resolved::Slice(file, offset, len) => read_slice(&file, offset, len, path).await,
    Resolved::Missing => Err(missing(path, "read")),
  }
}

/// Read `length` bytes starting at byte `offset`. Exact: a range extending past
/// end-of-file is an error, not a short read (callers clamp against
/// `stat().size` first, which is what HTTP 206 needs anyway).
pub async fn read_range(path: &str, offset: u64, length: u64) -> Result<Vec<u8>, String> {
  if is_content_uri(path) {
    let path = path.to_string();
    return with_content(move || {
      let err = |e| format!("read {path} at {offset}+{length}: {e}");
      let mut file = content::open(&path, OpenMode::Read)?;
      file.seek(SeekFrom::Start(offset)).map_err(err)?;
      let mut buf = vec![0u8; usize::try_from(length).map_err(|_| format!("read {path}: length {length} too large"))?];
      file.read_exact(&mut buf).map_err(err)?;
      Ok(buf)
    })
    .await;
  }
  match resolve(path) {
    Resolved::Plain(p) => {
      use tokio::io::{AsyncReadExt, AsyncSeekExt};
      let err = |e| format!("read {path} at {offset}+{length}: {e}");
      let mut file = tokio::fs::File::open(p).await.map_err(|e| format!("open {path}: {e}"))?;
      file.seek(std::io::SeekFrom::Start(offset)).await.map_err(err)?;
      let mut buf = vec![0u8; usize::try_from(length).map_err(|_| format!("read {path}: length {length} too large"))?];
      file.read_exact(&mut buf).await.map_err(err)?;
      Ok(buf)
    }
    Resolved::Slice(file, start, len) => {
      if offset.checked_add(length).map(|end| end > len).unwrap_or(true) {
        return Err(format!("read {path} at {offset}+{length}: past end of asset ({len} bytes)"));
      }
      read_slice(&file, start + offset, length, path).await
    }
    Resolved::Missing => Err(missing(path, "read")),
  }
}

/// How `write` and `write_blob` replace a file's contents. The default is in
/// place, the file and its permissions kept.
#[derive(Clone, Copy, Debug, Default)]
pub struct WriteOptions {
  /// A reader never sees a half-written file: the bytes go to a temporary
  /// file beside the target, made under a name nothing has, which is then
  /// renamed over it (the OS rename is atomic on one file system). The target is the file a symlink leads to,
  /// so the link stays a link, and the temporary takes the target's
  /// permissions before the rename (without `private`): a read-only file is
  /// replaced and stays read-only, on every platform (`ore::file_replace`).
  /// A failed write removes the temporary; a crash mid-write leaves the old
  /// file whole and a stray temporary beside it. A content document has no
  /// rename: the provider truncates and writes in place.
  pub atomic: bool,
  /// Only the owner reads the file, from before the bytes go in
  /// (`ore::file_private`). A file that cannot be private (another user's,
  /// or on a file system that keeps no permissions) is an error, its content
  /// kept, and a failed write leaves no new file. With `atomic` this is the
  /// temporary, and the target's owner and permissions are not kept. A
  /// content document has no permissions of its own, so there it is an error.
  pub private: bool,
}

/// Write bytes to a file, replacing any existing contents.
pub async fn write(path: &str, bytes: &[u8], options: WriteOptions) -> Result<(), String> {
  check_options(path, options)?;
  if is_content_uri(path) {
    let (path, bytes) = (path.to_string(), bytes.to_vec());
    return with_content(move || {
      content::open(&path, OpenMode::Write).and_then(|file| write_all(file, &bytes, &path, "write"))
    })
    .await;
  }
  check_writable(path, "write")?;
  let err = |e: std::io::Error| format!("write {path}: {e}");
  if options.atomic {
    let (atomic, mut file) = AtomicWrite::begin(path, options.private).await.map_err(err)?;
    let bytes = bytes.to_vec();
    let write = move || {
      let written = std::io::Write::write_all(&mut file, &bytes);
      Ok((file, written))
    };
    let (file, written) = blocking(write).await.map_err(err)?;
    if let Err(error) = written {
      // While the file is still open, so no other file can have its number.
      drop(atomic);
      return Err(err(error));
    }
    drop(file);
    return atomic.commit().await.map_err(err);
  }
  if !options.private {
    return tokio::fs::write(path, bytes).await.map_err(err);
  }
  let (target, bytes) = (written_file(path).await.map_err(err)?, bytes.to_vec());
  blocking(move || ore::file_private::write(&target, &bytes)).await.map_err(err)
}

/// Refuse a private write of a content document: who may read it is its
/// provider's to say.
fn check_options(path: &str, options: WriteOptions) -> Result<(), String> {
  if options.private && is_content_uri(path) {
    return Err(format!("write {path}: a content document cannot be private (its provider decides who reads it)"));
  }
  Ok(())
}

/// Run file work on the blocking pool. Work whose caller stopped waiting
/// still runs to its end, and what it returns is dropped there.
async fn blocking<T: Send + 'static>(
  work: impl FnOnce() -> Result<T, std::io::Error> + Send + 'static,
) -> Result<T, std::io::Error> {
  tokio::task::spawn_blocking(work).await?
}

// Distinguishes the temporary files of atomic writes in flight at once in
// this process (two writers of one target must not share a temporary).
pub(crate) static ATOMIC_WRITE_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The most names an atomic write tries for its temporary. A name is free
/// unless something else made a file there (a crashed process with the same
/// id left one, or another user guessed it), so a few are plenty.
pub(crate) const MAX_TEMPORARY_NAMES: usize = 32;

/// An atomic write in progress: the file renamed over and the temporary
/// beside it. Dropped before `commit` (a failed copy, or a write whose
/// future was dropped mid-copy), it removes the temporary; drop it before
/// the temporary's open file (`NewFile`).
struct AtomicWrite {
  target: PathBuf,
  temp: NewFile,
  /// The temporary is private, and its permissions stay.
  private: bool,
}

impl AtomicWrite {
  /// The temporary for `path`, made and open for writing: beside the file
  /// that is written (`written_file`), which is what the rename replaces (a
  /// symlink stays).
  async fn begin(path: &str, private: bool) -> Result<(AtomicWrite, std::fs::File), std::io::Error> {
    let target = written_file(path).await?;
    // The guard is made with the file, so a write dropped here leaves none.
    blocking(move || AtomicWrite::make(target, private)).await
  }

  /// Make the temporary at a name nothing has: whatever is there, a symlink
  /// too, is not this write's to follow, to cut or to remove.
  fn make(target: PathBuf, private: bool) -> Result<(AtomicWrite, std::fs::File), std::io::Error> {
    let dir = target.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let name = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if name.is_empty() {
      return Err(std::io::Error::other("not a file path"));
    }
    for _ in 0..MAX_TEMPORARY_NAMES {
      let seq = ATOMIC_WRITE_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
      let temp = dir.join(format!(".{name}.{}.{seq}.tmp", std::process::id()));
      let made = match private {
        true => ore::file_private::create_new(&temp),
        false => ore::file_new::create(&temp),
      };
      match made {
        Ok((temp, file)) => return Ok((AtomicWrite { target, temp, private }, file)),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
      }
    }
    Err(std::io::Error::new(
      std::io::ErrorKind::AlreadyExists,
      format!("every name tried for the temporary file is taken ({MAX_TEMPORARY_NAMES})"),
    ))
  }

  /// Give the temporary the target's permissions (when the target exists:
  /// the unix mode, the Windows read-only flag), unless it is private, and
  /// rename it over the target, a read-only one too (`ore::file_replace`).
  async fn commit(self) -> Result<(), std::io::Error> {
    if !self.private {
      if let Ok(meta) = tokio::fs::metadata(&self.target).await {
        tokio::fs::set_permissions(self.temp.path(), meta.permissions()).await?;
      }
    }
    let AtomicWrite { target, temp, .. } = self;
    blocking(move || {
      ore::file_replace::replace(temp.path(), &target)?;
      temp.keep();
      Ok(())
    })
    .await
  }
}

/// The file a write of `path` writes: the one a symlink leads to, and for a
/// dangling one the file it names, which the write then makes.
async fn written_file(path: &str) -> Result<PathBuf, std::io::Error> {
  match tokio::fs::canonicalize(path).await {
    Ok(target) => Ok(target),
    Err(_) => link_target(Path::new(path)).await,
  }
}

/// The most symlinks a dangling link's path is followed through, as the
/// OS bounds a path's resolution (Linux's `MAXSYMLINKS`).
const MAX_SYMLINK_HOPS: usize = 40;

/// The file `path` names when it does not exist yet: `path` itself, or
/// for a (chain of) dangling symlink(s) the missing file the last one names,
/// relative to the link's directory. A loop is the OS's error.
async fn link_target(path: &Path) -> Result<PathBuf, std::io::Error> {
  let mut at = path.to_path_buf();
  for _ in 0..MAX_SYMLINK_HOPS {
    match tokio::fs::read_link(&at).await {
      // `join` keeps an absolute link target as it is.
      Ok(next) => at = at.parent().map_or_else(|| next.clone(), |dir| dir.join(&next)),
      Err(_) => return Ok(at),
    }
  }
  Err(std::io::Error::other("too many levels of symbolic links"))
}

/// The most bytes a write or an append of a Blob reads into memory before
/// it touches the target: the parts that may read the target (`staged`).
/// A Blob with more fails before the target is touched. The
/// cap of a whole-body read (`stream::BODY_READ_MAX_BYTES`), so one bound
/// serves both; no option sets it: on a path, `atomic` copies any size.
pub const BLOB_COPY_MEMORY_MAX_BYTES: u64 = crate::stream::BODY_READ_MAX_BYTES;

/// Write the bytes of `blob` to a file, replacing its contents, part by
/// part (a file part read from disk as it is copied, never through a
/// script). With `atomic` (a path; a content document has no rename),
/// through a temporary file renamed over the target, any
/// size, the target whole whatever fails. Without it, in place, the file
/// itself kept (its links, its permissions): every file part's snapshot is
/// checked before the target is cut, and the parts that may read the
/// target (`staged`) are read into memory first, at most
/// `BLOB_COPY_MEMORY_MAX_BYTES` of them; the other parts stream. A source
/// that changes during the copy then cuts the target short. A failed read keeps its `BlobError`
/// (`BlobError::of`); a file error names the path.
pub async fn write_blob(path: &str, blob: &Blob, options: WriteOptions) -> Result<(), std::io::Error> {
  write_blob_within(path, blob, options, BLOB_COPY_MEMORY_MAX_BYTES).await
}

/// `write_blob` with `memory_max` in place of `BLOB_COPY_MEMORY_MAX_BYTES`.
pub(crate) async fn write_blob_within(
  path: &str,
  blob: &Blob,
  options: WriteOptions,
  memory_max: u64,
) -> Result<(), std::io::Error> {
  let err = |e: std::io::Error| std::io::Error::other(format!("write {path}: {e}"));
  check_options(path, options).map_err(std::io::Error::other)?;
  if options.atomic && !is_content_uri(path) {
    check_writable(path, "write").map_err(std::io::Error::other)?;
    let (atomic, file) = AtomicWrite::begin(path, options.private).await.map_err(err)?;
    let mut file = tokio::fs::File::from_std(file);
    // As in `pour_private`: this one drops first.
    let atomic = atomic;
    pour(&mut file, blob.stream(), err).await?;
    drop(file);
    return atomic.commit().await.map_err(err);
  }
  let source = staged(path, blob, memory_max, "write").await?;
  if is_content_uri(path) {
    return pour(&mut open_content(path, OpenMode::Write).await?, source, err).await;
  }
  check_writable(path, "write").map_err(std::io::Error::other)?;
  if !options.private {
    return pour(&mut tokio::fs::File::create(path).await.map_err(err)?, source, err).await;
  }
  pour_private(path, source, err).await
}

/// Write `source` to the file at `path` in place, private from before the
/// bytes go in. A write that fails, or is dropped, removes a file it made,
/// if the path still names that one.
pub(crate) async fn pour_private(
  path: &str,
  source: ByteStream,
  err: impl Fn(std::io::Error) -> std::io::Error,
) -> Result<(), std::io::Error> {
  let target = written_file(path).await.map_err(&err)?;
  let Opened { file, made } = blocking(move || ore::file_private::open(&target)).await.map_err(&err)?;
  let mut file = tokio::fs::File::from_std(file);
  // Locals drop last to first: `made` looks at the path while the file is
  // still open, so no other file can have its number.
  let made = made;
  pour(&mut file, source, err).await?;
  if let Some(made) = made {
    made.keep();
  }
  Ok(())
}

/// Append the bytes of `blob` to a file, creating it if missing, by the
/// rule of a write in place: every file part's snapshot is checked first,
/// so a changed source appends nothing, and the parts that may read the
/// target are read into memory first (the file as it was appended). A failure later
/// in the copy leaves what was appended so far. Errors as `write_blob`.
pub async fn append_blob(path: &str, blob: &Blob) -> Result<(), std::io::Error> {
  append_blob_within(path, blob, BLOB_COPY_MEMORY_MAX_BYTES).await
}

/// `append_blob` with `memory_max` in place of `BLOB_COPY_MEMORY_MAX_BYTES`.
pub(crate) async fn append_blob_within(path: &str, blob: &Blob, memory_max: u64) -> Result<(), std::io::Error> {
  let err = |e: std::io::Error| std::io::Error::other(format!("append {path}: {e}"));
  if !is_content_uri(path) {
    check_writable(path, "append").map_err(std::io::Error::other)?;
  }
  let source = staged(path, blob, memory_max, "append").await?;
  let mut file = match is_content_uri(path) {
    true => open_content(path, OpenMode::Append).await?,
    false => tokio::fs::OpenOptions::new().create(true).append(true).open(path).await.map_err(err)?,
  };
  pour(&mut file, source, err).await
}

/// What a copy in place to `path` reads, decided before the target is
/// touched: the blob's parts that may read the target read now, the others
/// streamed as the copy goes. A part may read the target when it is a
/// content document (two locations can name one document, and a document
/// can be the file at a path), or, on a path target, the target's file by
/// identity (`ore::file_id`: a hard link and a symlink are the file they
/// name). A changed file part, or parts to read now over `memory_max`
/// bytes, is the error.
async fn staged(path: &str, blob: &Blob, memory_max: u64, what: &str) -> Result<ByteStream, std::io::Error> {
  if blob.file_paths().next().is_none() {
    return Ok(blob.stream());
  }
  blob.check().await.map_err(std::io::Error::other)?;
  let first = parts_reading(blob, path).await;
  if first.is_empty() {
    return Ok(blob.stream());
  }
  let reads_first = |part: &str| first.contains(part);
  let size = blob.file_bytes(reads_first);
  if size > memory_max {
    let reason = match (is_content_uri(path), what) {
      (true, _) => "a copy to a document reads the Blob's documents into memory first".to_string(),
      (false, "write") => {
        "they may read this file, so the write reads them into memory first; write with atomic".to_string()
      }
      (false, _) => format!("they may read this file, so the {what} reads them into memory first"),
    };
    return Err(std::io::Error::other(format!(
      "{what} {path}: the Blob's parts to read first are {size} bytes, more than {memory_max}: {reason}"
    )));
  }
  let read = blob.read_files(reads_first).await.map_err(std::io::Error::other)?;
  Ok(read.stream())
}

/// The locations of `blob`'s file parts that may read the target `path`
/// (see `staged`). A target that does not exist is read by no path part.
async fn parts_reading(blob: &Blob, path: &str) -> std::collections::HashSet<String> {
  let (documents, paths): (Vec<String>, Vec<String>) =
    blob.file_paths().map(str::to_string).partition(|part| is_content_uri(part));
  let mut first: std::collections::HashSet<String> = documents.into_iter().collect();
  if is_content_uri(path) || paths.is_empty() {
    return first;
  }
  let target = path.to_string();
  let same = tokio::task::spawn_blocking(move || {
    let Some(target) = ore::file_id::of(Path::new(&target)) else {
      return Vec::new();
    };
    paths.into_iter().filter(|part| ore::file_id::of(Path::new(part)).as_ref() == Some(&target)).collect()
  })
  .await;
  match same {
    Ok(same) => first.extend(same),
    // The check could not run: read every part first, which is safe either
    // way.
    Err(_) => first.extend(blob.file_paths().map(str::to_string)),
  }
  first
}

/// A content document opened as an async file.
async fn open_content(path: &str, mode: OpenMode) -> Result<tokio::fs::File, std::io::Error> {
  let uri = path.to_string();
  let file = with_content(move || content::open(&uri, mode)).await.map_err(std::io::Error::other)?;
  Ok(tokio::fs::File::from_std(file))
}

/// Write every chunk of `stream` to `file` and flush it (see `append` on
/// why the flush matters). `err` names a failure of the file.
async fn pour(
  file: &mut tokio::fs::File,
  mut stream: ByteStream,
  err: impl Fn(std::io::Error) -> std::io::Error,
) -> Result<(), std::io::Error> {
  use tokio::io::AsyncWriteExt;
  while let Some(chunk) = std::future::poll_fn(|cx| stream.as_mut().poll_next(cx)).await {
    file.write_all(&chunk?).await.map_err(&err)?;
  }
  file.flush().await.map_err(err)
}

/// Remove a file. Missing is not an error: the caller wants it gone, and it
/// is (a record dropped twice, a cleanup after a crash). A content
/// document is removed by its provider, and a missing one is no error
/// either.
pub async fn remove(path: &str) -> Result<(), String> {
  if is_content_uri(path) {
    let path = path.to_string();
    return with_content(move || match content::find(&path, "remove")? {
      None => Ok(()),
      Some(_) => content::remove(&path, "remove"),
    })
    .await;
  }
  check_writable(path, "remove")?;
  match tokio::fs::remove_file(path).await {
    Ok(()) => Ok(()),
    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
    Err(e) => Err(format!("remove {path}: {e}")),
  }
}

/// What `rm` does beyond removing one file: Node's `fs.rm` options.
#[derive(Clone, Copy, Debug, Default)]
pub struct RmOptions {
  /// A directory is removed with everything below it; without, a directory
  /// is an error.
  pub recursive: bool,
  /// A missing path is not an error.
  pub force: bool,
}

/// Remove a file, a symlink (the link itself, never what it points to) or,
/// with `recursive`, a directory and everything below it: Node's `fs.rm`.
/// A missing path is an error unless `force`; a directory without
/// `recursive` is an error and stays. The tree is removed by std's
/// `remove_dir_all`, which follows no symlink below the root either and
/// does not race a link swapped in during the walk; a file below that
/// cannot be removed ends it with an error, never a retry, and leaves the
/// rest. A content document is removed by its provider, under the same
/// rules: a missing one is an error unless `force`, a folder needs
/// `recursive` (the provider removes what it holds). Every error starts
/// `rm <path>: `.
pub async fn rm(path: &str, options: RmOptions) -> Result<(), String> {
  if is_content_uri(path) {
    let path = path.to_string();
    return with_content(move || match content::find(&path, "rm")? {
      None if options.force => Ok(()),
      None => Err(content::failed("rm", &path, "no such document")),
      Some(stat) if !options.recursive && stat.file_type == "directory" => {
        Err(content::failed("rm", &path, "a directory (pass recursive: true to remove it)"))
      }
      Some(_) => content::remove(&path, "rm"),
    })
    .await;
  }
  check_writable(path, "rm")?;
  let target = PathBuf::from(path);
  let removed = tokio::task::spawn_blocking(move || -> Result<(), std::io::Error> {
    let kind = std::fs::symlink_metadata(&target)?.file_type();
    if kind.is_symlink() {
      // The link itself, whatever it points to: remove_file takes a link
      // to a file (and every link off Windows); on Windows a link to a
      // directory (or a junction) is a directory entry, which only
      // remove_dir takes. The first error is the one reported.
      std::fs::remove_file(&target).or_else(|first| std::fs::remove_dir(&target).map_err(|_| first))
    } else if kind.is_dir() {
      if !options.recursive {
        return Err(std::io::Error::new(
          std::io::ErrorKind::IsADirectory,
          "a directory (pass recursive: true to remove it)",
        ));
      }
      std::fs::remove_dir_all(&target)
    } else {
      std::fs::remove_file(&target)
    }
  })
  .await
  .unwrap_or_else(|e| Err(std::io::Error::other(e)));
  match removed {
    Ok(()) => Ok(()),
    Err(e) if options.force && e.kind() == std::io::ErrorKind::NotFound => Ok(()),
    Err(e) => Err(format!("rm {path}: {e}")),
  }
}

/// Move a file or directory from `from` to `to`. The OS rename: an existing
/// target is replaced (a read-only file too, on every platform:
/// `ore::file_replace`), a missing source is an error (nothing moved), and
/// a move across filesystems fails rather than falling back to a copy.
/// Parent directories of `to` are not created.
pub async fn rename(from: &str, to: &str) -> Result<(), String> {
  if is_content_uri(from) || is_content_uri(to) {
    return Err(not_a_path(if is_content_uri(from) { from } else { to }, "rename"));
  }
  check_writable(from, "rename")?;
  check_writable(to, "rename to")?;
  let (source, target) = (PathBuf::from(from), PathBuf::from(to));
  let renamed = tokio::task::spawn_blocking(move || ore::file_replace::replace(&source, &target)).await;
  renamed.unwrap_or_else(|e| Err(std::io::Error::other(e))).map_err(|e| format!("rename {from} to {to}: {e}"))
}

/// Append bytes to a file, creating it if missing.
pub async fn append(path: &str, bytes: &[u8]) -> Result<(), String> {
  use tokio::io::AsyncWriteExt;
  if is_content_uri(path) {
    let (path, bytes) = (path.to_string(), bytes.to_vec());
    return with_content(move || {
      content::open(&path, OpenMode::Append).and_then(|file| write_all(file, &bytes, &path, "append"))
    })
    .await;
  }
  check_writable(path, "append")?;
  let err = |e| format!("append {path}: {e}");
  let mut file = tokio::fs::OpenOptions::new().create(true).append(true).open(path).await.map_err(err)?;
  file.write_all(bytes).await.map_err(err)?;
  // write_all resolves once tokio has queued the bytes for a background
  // blocking write, not once they are in the file. Without the flush the next
  // append (a new O_APPEND handle) can land before this one, and a failed
  // write would be reported as success.
  file.flush().await.map_err(err)
}

/// Open a file for seekable, on-demand reads (e.g. feeding a streaming audio
/// decoder) without pulling it into memory. Sync and a plain `std::fs::File`
/// because the handle is read from a foreign decode thread, not the tokio
/// runtime.
pub fn open_seekable(path: &str) -> Result<SeekableReader, String> {
  if is_content_uri(path) {
    let file = content::open(path, OpenMode::Read)?;
    return Ok(Box::new(file));
  }
  match resolve(path) {
    Resolved::Plain(p) => {
      let file = std::fs::File::open(p).map_err(|e| format!("open {path}: {e}"))?;
      Ok(Box::new(file))
    }
    Resolved::Slice(file, offset, len) => {
      let file = std::fs::File::open(file).map_err(|e| format!("open {path}: {e}"))?;
      Ok(Box::new(FileWindow { file, start: offset, len, pos: 0 }))
    }
    Resolved::Missing => Err(missing(path, "open")),
  }
}

/// Create `path` (truncating an existing file) for a native writer to
/// stream into on its own thread (a recording): a plain path, or a content
/// document opened for writing. Refuses a path under the assets mount.
pub fn create_file(path: &str) -> Result<std::fs::File, String> {
  if is_content_uri(path) {
    return content::open(path, OpenMode::Write);
  }
  check_writable(path, "create")?;
  std::fs::File::create(path).map_err(|e| format!("create {path}: {e}"))
}

/// Whether `path` exists and is a regular file. A missing path (or any stat
/// error) is reported as `false`, not an error.
pub async fn file_exists(path: &str) -> bool {
  if is_content_uri(path) {
    return stat(path).await.map(|s| s.file_type == "file").unwrap_or(false);
  }
  match resolve(path) {
    Resolved::Plain(p) => tokio::fs::metadata(p).await.map(|m| m.is_file()).unwrap_or(false),
    Resolved::Slice(..) => true,
    Resolved::Missing => false,
  }
}

/// Stat a path. Errors if it does not exist or cannot be read.
pub async fn stat(path: &str) -> Result<StatInfo, String> {
  if is_content_uri(path) {
    let path = path.to_string();
    return with_content(move || content::stat(&path)).await;
  }
  match resolve(path) {
    Resolved::Plain(p) => {
      let meta = tokio::fs::metadata(p).await.map_err(|e| format!("stat {path}: {e}"))?;
      Ok(StatInfo { size: meta.len(), file_type: type_str(meta.file_type()), mtime_ms: mtime_ms(&meta) })
    }
    Resolved::Slice(_, _, len) => Ok(StatInfo { size: len, file_type: "file", mtime_ms: None }),
    Resolved::Missing => {
      // A packed "directory" is any index prefix; report it so dir().exists()
      // and stat agree with the synthesized listings.
      if packed_dir_entries(path).is_some_and(|e| !e.is_empty()) {
        Ok(StatInfo { size: 0, file_type: "directory", mtime_ms: None })
      } else {
        Err(missing(path, "stat"))
      }
    }
  }
}

/// Create a directory, including any missing parents. Succeeds if it already
/// exists.
pub async fn create_dir(path: &str) -> Result<(), String> {
  if is_content_uri(path) {
    return Err(not_a_path(path, "create dir"));
  }
  check_writable(path, "create dir")?;
  tokio::fs::create_dir_all(path).await.map_err(|e| format!("create dir {path}: {e}"))
}

/// Whether `path` exists and is a directory. A missing path (or any stat error)
/// is reported as `false`, not an error.
pub async fn dir_exists(path: &str) -> bool {
  if is_content_uri(path) {
    return stat(path).await.map(|s| s.file_type == "directory").unwrap_or(false);
  }
  match resolve(path) {
    Resolved::Plain(p) => tokio::fs::metadata(p).await.map(|m| m.is_dir()).unwrap_or(false),
    Resolved::Slice(..) => false,
    Resolved::Missing => packed_dir_entries(path).is_some_and(|e| !e.is_empty()),
  }
}

/// The canonical absolute path: symlinks resolved, `.`/`..` collapsed, the
/// spelling the OS reports. Errors if the path does not exist. What a registry
/// keys on, so two processes agree on a path and not on its spelling.
pub async fn realpath(path: &str) -> Result<String, String> {
  if is_content_uri(path) {
    return Err(not_a_path(path, "realpath"));
  }
  let canonical = tokio::fs::canonicalize(path).await.map_err(|e| format!("realpath {path}: {e}"))?;
  Ok(strip_verbatim(canonical))
}

// Windows canonicalize yields verbatim (`\\?\C:\...`) paths; strip the prefix so
// the result matches what everything else (node's realpath, the shell) prints.
fn strip_verbatim(path: PathBuf) -> String {
  let s = path.to_string_lossy().into_owned();
  if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
    return format!(r"\\{rest}");
  }
  s.strip_prefix(r"\\?\").map(str::to_string).unwrap_or(s)
}

/// The files whose path matches the glob `pattern` (`path::matches_glob`
/// has the language), sorted, each as the path from `cwd`. Files only: a
/// directory is walked, never listed. Without `cwd` the pattern stands
/// against the process cwd like any relative path, which makes one that
/// starts in `assets/` or `isolates/` a question to the assets mount while
/// one is set; with `cwd` it is that directory as the OS has it. Errs on a
/// malformed pattern and on a directory that cannot be read.
pub async fn glob(pattern: &str, cwd: Option<&str>) -> Result<Vec<String>, String> {
  let compiled = crate::path::glob_pattern(pattern).map_err(|e| format!("glob: {e}"))?;
  let mut root = cwd.map(PathBuf::from);
  if root.is_none() && is_asset_path(pattern) {
    match ASSETS_BASE.read().expect("assets base lock").as_ref() {
      Some(AssetsBase::Dir(base)) => root = Some(base.clone()),
      Some(AssetsBase::Packed { index, .. }) => return Ok(matching_paths(index.keys(), &compiled)),
      None => {}
    }
  }
  let pattern = pattern.to_string();
  tokio::task::spawn_blocking(move || scan(&pattern, root)).await.map_err(|e| format!("glob: {e}"))?
}

/// The `paths` the compiled pattern matches, sorted: the scan of a packed
/// mount, whose files are the keys of its index.
pub(crate) fn matching_paths<'a>(paths: impl Iterator<Item = &'a String>, pattern: &::glob::Pattern) -> Vec<String> {
  let mut out: Vec<String> =
    paths.filter(|path| pattern.matches_with(path, crate::path::GLOB_OPTIONS)).cloned().collect();
  out.sort();
  out
}

/// What the crate's scan is asked for a pattern that closes with this
/// segment: to the matcher a closing `**` is everything below, to the scan
/// it is the directories below, so the scan is asked for their entries.
const GLOBSTAR: &str = "**";
const ENTRIES_BELOW: &str = "/*";

// The scan of the file system, blocking. The crate walks only the
// directories the pattern can match in.
fn scan(pattern: &str, root: Option<PathBuf>) -> Result<Vec<String>, String> {
  let closes_with_globstar = pattern == GLOBSTAR || pattern.ends_with(&format!("/{GLOBSTAR}"));
  let mut scanned = pattern.to_string();
  if closes_with_globstar {
    scanned.push_str(ENTRIES_BELOW);
  }
  if let Some(root) = &root {
    scanned = format!("{}/{scanned}", ::glob::Pattern::escape(&root.to_string_lossy()));
  }
  let entries =
    ::glob::glob_with(&scanned, crate::path::GLOB_OPTIONS).map_err(|e| format!("glob {pattern}: {}", e.msg))?;
  let mut out = Vec::new();
  for entry in entries {
    let path = entry.map_err(|e| format!("glob {pattern}: {}: {}", e.path().display(), e.error()))?;
    if !path.is_file() {
      continue;
    }
    let from_root = match &root {
      Some(root) => path.strip_prefix(root).unwrap_or(&path),
      None => &path,
    };
    out.push(from_root.to_string_lossy().into_owned());
  }
  out.sort();
  Ok(out)
}

/// List a directory's entries; `DirEntry::kind` is the same set as
/// `StatInfo::file_type`.
pub async fn read_dir(path: &str) -> Result<Vec<DirEntry>, String> {
  if is_content_uri(path) {
    let path = path.to_string();
    return with_content(move || content::list(&path)).await;
  }
  match resolve(path) {
    Resolved::Plain(p) => {
      let mut entries = tokio::fs::read_dir(p).await.map_err(|e| format!("read dir {path}: {e}"))?;
      let mut out = Vec::new();
      while let Some(entry) = entries.next_entry().await.map_err(|e| format!("read dir {path}: {e}"))? {
        let name = entry.file_name().to_string_lossy().into_owned();
        let ft = entry.file_type().await.map_err(|e| format!("read dir {path}: {e}"))?;
        out.push(DirEntry { path: entry_path(path, &name), name, kind: type_str(ft) });
      }
      Ok(out)
    }
    Resolved::Slice(..) => Err(format!("read dir {path}: not a directory")),
    Resolved::Missing => match packed_dir_entries(path) {
      Some(entries) if !entries.is_empty() => {
        Ok(entries.into_iter().map(|(name, kind)| DirEntry { path: entry_path(path, &name), name, kind }).collect())
      }
      _ => Err(missing(path, "read dir")),
    },
  }
}

// A directory entry's path: the directory's path as the caller spelled it,
// joined with `/` on every OS (Windows accepts it), so an entry lists the
// same on disk and in a pack.
fn entry_path(dir: &str, name: &str) -> String {
  format!("{}/{name}", dir.trim_end_matches('/'))
}

// Synthesize a packed-index directory listing: the immediate children of
// `path` across every indexed file path. None when no packed mount is active.
fn packed_dir_entries(path: &str) -> Option<Vec<(String, &'static str)>> {
  if !is_asset_path(path) {
    return None;
  }
  let lock = ASSETS_BASE.read().expect("assets base lock");
  let Some(AssetsBase::Packed { index, .. }) = lock.as_ref() else { return None };
  let prefix = format!("{}/", path.trim_end_matches('/'));
  let mut out: Vec<(String, &'static str)> = Vec::new();
  for key in index.keys() {
    let Some(rest) = key.strip_prefix(&prefix) else { continue };
    let (name, kind) = match rest.split_once('/') {
      Some((dir, _)) => (dir, "directory"),
      None => (rest, "file"),
    };
    if !out.iter().any(|(n, _)| n == name) {
      out.push((name.to_string(), kind));
    }
  }
  out.sort_by(|a, b| a.0.cmp(&b.0));
  Some(out)
}

/// A clamped view of a larger file: reads and seeks confined to
/// `[start, start + len)`. Backs seekable sources for assets packed inside the
/// executable image, so streaming consumers (audio decode) pull ranges on
/// demand without unpacking.
pub(crate) struct FileWindow {
  pub(crate) file: std::fs::File,
  pub(crate) start: u64,
  pub(crate) len: u64,
  pub(crate) pos: u64,
}

impl Read for FileWindow {
  fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
    let remaining = self.len.saturating_sub(self.pos);
    if remaining == 0 {
      return Ok(0);
    }
    let cap = usize::try_from(remaining).unwrap_or(usize::MAX).min(buf.len());
    self.file.seek(SeekFrom::Start(self.start + self.pos))?;
    let n = self.file.read(&mut buf[..cap])?;
    self.pos += n as u64;
    Ok(n)
  }
}

impl Seek for FileWindow {
  fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
    let target = match pos {
      SeekFrom::Start(n) => Some(n),
      SeekFrom::End(n) => self.len.checked_add_signed(n),
      SeekFrom::Current(n) => self.pos.checked_add_signed(n),
    };
    // Like File: seeking past end is allowed (reads return 0), before start is not.
    let Some(target) = target else {
      return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "seek before start of asset"));
    };
    self.pos = target;
    Ok(self.pos)
  }
}

fn type_str(ft: std::fs::FileType) -> &'static str {
  if ft.is_file() {
    "file"
  } else if ft.is_dir() {
    "directory"
  } else if ft.is_symlink() {
    "symlink"
  } else {
    "other"
  }
}

fn mtime_ms(meta: &std::fs::Metadata) -> Option<i64> {
  let mtime = meta.modified().ok()?;
  let dur = mtime.duration_since(std::time::SystemTime::UNIX_EPOCH).ok()?;
  i64::try_from(dur.as_millis()).ok()
}

/// What happened to `WatchEvent::path`. `Rename` names the path a file now
/// has (the target of a rename: an editor's atomic save shows up as one); the
/// old name of a rename arrives as `Remove`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchKind {
  Create,
  Modify,
  Remove,
  Rename,
}

impl WatchKind {
  /// The kind's name as the marshalling layers spell it.
  pub fn as_str(self) -> &'static str {
    match self {
      WatchKind::Create => "create",
      WatchKind::Modify => "modify",
      WatchKind::Remove => "remove",
      WatchKind::Rename => "rename",
    }
  }
}

/// One change under a watched directory: the absolute path of the entry and
/// what happened to it. Raw and undebounced; a save typically arrives as
/// several events, and coalescing is the caller's job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchEvent {
  pub kind: WatchKind,
  pub path: String,
}

/// A directory watch: OS change notifications (notify) for one directory,
/// optionally its whole tree, delivered as `WatchEvent`s through `recv`.
/// Dropping the watcher stops the watch.
pub struct DirWatcher {
  _watcher: notify::RecommendedWatcher,
  rx: tokio::sync::mpsc::UnboundedReceiver<WatchEvent>,
}

impl DirWatcher {
  /// Start watching `path` (`recursive`: the tree below it too). `Err` if the
  /// directory does not exist or the OS watch could not be installed.
  pub fn open(path: &str, recursive: bool) -> Result<DirWatcher, String> {
    use notify::Watcher;

    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let watched = path.to_string();
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| match res {
      Ok(event) => {
        for out in translate(event) {
          if tx.send(out).is_err() {
            break;
          }
        }
      }
      Err(e) => log::warn!("Watch {watched}: {e}"),
    })
    .map_err(|e| format!("watch {path}: {e}"))?;
    let mode = if recursive { notify::RecursiveMode::Recursive } else { notify::RecursiveMode::NonRecursive };
    watcher.watch(std::path::Path::new(path), mode).map_err(|e| format!("watch {path}: {e}"))?;
    Ok(DirWatcher { _watcher: watcher, rx })
  }

  /// The next change; `None` once the watch is gone.
  pub async fn recv(&mut self) -> Option<WatchEvent> {
    self.rx.recv().await
  }
}

// Flatten a notify event into our kinds, one per path. Access events are
// noise; a rename's two halves become a Remove of the old name and a Rename
// of the new one, so every event names a path that exists after it (except
// Remove). Anything notify cannot classify is a Modify.
fn translate(event: notify::Event) -> Vec<WatchEvent> {
  use notify::event::{ModifyKind, RenameMode};
  use notify::EventKind;

  let as_string = |p: &PathBuf| p.to_string_lossy().into_owned();
  let all = |kind: WatchKind| -> Vec<WatchEvent> {
    event.paths.iter().map(|p| WatchEvent { kind, path: as_string(p) }).collect()
  };
  match event.kind {
    EventKind::Access(_) => Vec::new(),
    EventKind::Create(_) => all(WatchKind::Create),
    EventKind::Remove(_) => all(WatchKind::Remove),
    EventKind::Modify(ModifyKind::Name(RenameMode::From)) => all(WatchKind::Remove),
    EventKind::Modify(ModifyKind::Name(RenameMode::To)) => all(WatchKind::Rename),
    EventKind::Modify(ModifyKind::Name(RenameMode::Both)) => {
      let mut out = Vec::new();
      if let Some(from) = event.paths.first() {
        out.push(WatchEvent { kind: WatchKind::Remove, path: as_string(from) });
      }
      if let Some(to) = event.paths.get(1) {
        out.push(WatchEvent { kind: WatchKind::Rename, path: as_string(to) });
      }
      out
    }
    EventKind::Modify(ModifyKind::Name(_)) => all(WatchKind::Rename),
    EventKind::Modify(_) | EventKind::Any | EventKind::Other => all(WatchKind::Modify),
  }
}
