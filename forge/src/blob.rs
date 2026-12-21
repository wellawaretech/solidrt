//! The bytes behind a `Blob`, engine-free: an immutable list of parts, each
//! shared bytes or a range of a file, read when they are used. Cloning a
//! `Blob`, slicing it and joining blobs share the parts and copy no byte, so
//! a `File` over a file on disk is a path, a range and a snapshot until it
//! is read, uploaded or written somewhere.
//!
//! A file part keeps the size and the modification time the file had when
//! the blob was made (`from_file`). A read checks them first: a file that
//! changed since (another size, another time, or gone) fails the read with
//! `BlobError::NotReadable`, as the File API says. Where the platform gives
//! no modification time, only the size is compared; a file that ends before
//! the range does is the same failure. File parts read through `forge::fs`,
//! so packed assets and content documents work as paths do.

use std::future::Future;
use std::io::{self, Read, Seek, SeekFrom};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use bytes::Bytes;
use futures_core::Stream;

use crate::fs;
use crate::seek::SeekableReader;
use crate::stream::ByteStream;

/// The most bytes one chunk of a file part holds when a blob is streamed:
/// the read size of a file part, and so of an upload or a copy to a file.
pub const BLOB_STREAM_CHUNK_BYTES: usize = 64 * 1024;

/// An immutable list of byte parts. Cheap to clone: the parts are shared.
#[derive(Clone, Default)]
pub struct Blob {
  parts: Arc<[Part]>,
  size: u64,
}

#[derive(Clone)]
enum Part {
  Bytes(Bytes),
  File(FileRange),
}

/// `len` bytes of the file at `path` from `offset` on, with the file's
/// size and modification time when the blob was made.
#[derive(Clone)]
struct FileRange {
  path: Arc<str>,
  offset: u64,
  len: u64,
  size: u64,
  mtime_ms: Option<i64>,
}

/// Why a read of a blob failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BlobError {
  /// A file part cannot be read: the file changed since the blob was made,
  /// is gone, or refuses the read. The File API's `NotReadableError`.
  NotReadable(String),
  /// Anything else (the read could not be run, the bytes do not fit in
  /// memory).
  Io(String),
}

impl std::fmt::Display for BlobError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      BlobError::NotReadable(message) | BlobError::Io(message) => f.write_str(message),
    }
  }
}

impl std::error::Error for BlobError {}

impl BlobError {
  /// The blob error a stream error carries (a `Blob::stream` chunk), or an
  /// `Io` of its text for an error from elsewhere.
  pub fn of(error: &io::Error) -> BlobError {
    match error.get_ref().and_then(|inner| inner.downcast_ref::<BlobError>()) {
      Some(blob) => blob.clone(),
      None => BlobError::Io(error.to_string()),
    }
  }
}

fn not_readable(message: String) -> io::Error {
  io::Error::other(BlobError::NotReadable(message))
}

impl Part {
  fn len(&self) -> u64 {
    match self {
      Part::Bytes(bytes) => bytes.len() as u64,
      Part::File(range) => range.len,
    }
  }

  /// The bytes `start..end` of this part (`start <= end <= len`).
  fn cut(&self, start: u64, end: u64) -> Part {
    match self {
      // In range of the part's own length, so within `usize`.
      Part::Bytes(bytes) => Part::Bytes(bytes.slice(start as usize..end as usize)),
      Part::File(range) => Part::File(FileRange { offset: range.offset + start, len: end - start, ..range.clone() }),
    }
  }
}

impl Blob {
  fn from_parts(parts: Vec<Part>) -> Blob {
    let parts: Vec<Part> = parts.into_iter().filter(|part| part.len() > 0).collect();
    let size = parts.iter().map(Part::len).sum();
    Blob { parts: parts.into(), size }
  }

  /// A blob of `bytes`, shared, not copied.
  pub fn from_bytes(bytes: impl Into<Bytes>) -> Blob {
    Blob::from_parts(vec![Part::Bytes(bytes.into())])
  }

  /// The blobs one after the other, their parts shared.
  pub fn concat(blobs: impl IntoIterator<Item = Blob>) -> Blob {
    Blob::from_parts(blobs.into_iter().flat_map(|blob| blob.parts.iter().cloned().collect::<Vec<_>>()).collect())
  }

  /// A blob over the whole file at `path`, read only when it is used, and
  /// the file's metadata at this moment (the snapshot a read checks). `Err`
  /// when the path is no file.
  pub async fn from_file(path: &str) -> Result<(Blob, fs::StatInfo), String> {
    let stat = fs::stat(path).await?;
    if stat.file_type != "file" {
      return Err(format!("blob {path}: not a file"));
    }
    let range = FileRange { path: path.into(), offset: 0, len: stat.size, size: stat.size, mtime_ms: stat.mtime_ms };
    // The one part stays even when the file is empty: a read still checks it.
    Ok((Blob { parts: Arc::from([Part::File(range)]), size: stat.size }, stat))
  }

  /// The number of bytes.
  pub fn size(&self) -> u64 {
    self.size
  }

  /// The bytes `start..end`, clamped to the blob (an `end` before `start`
  /// is empty). Shares the parts.
  pub fn slice(&self, start: u64, end: u64) -> Blob {
    let end = end.min(self.size);
    let start = start.min(end);
    let mut parts = Vec::new();
    let mut at = 0u64;
    for part in self.parts.iter() {
      let (from, to) = (at, at + part.len());
      at = to;
      let (cut_from, cut_to) = (start.max(from), end.min(to));
      if cut_from < cut_to {
        parts.push(part.cut(cut_from - from, cut_to - from));
      }
    }
    Blob::from_parts(parts)
  }

  /// The File API's `slice(start, end)` range over a blob of `size` bytes:
  /// a negative index counts from the end, each is clamped to `0..=size`,
  /// and the end is at least the start. An absent start is 0, an absent end
  /// the size.
  pub fn relative_range(size: u64, start: Option<i64>, end: Option<i64>) -> (u64, u64) {
    let relative = |index: Option<i64>, absent: u64| match index {
      None => absent,
      Some(n) if n < 0 => size.saturating_sub(n.unsigned_abs()),
      Some(n) => (n as u64).min(size),
    };
    let from = relative(start, 0);
    (from, relative(end, size).max(from))
  }

  /// The bytes as one shared buffer when the blob is in memory in one part
  /// (or empty): the path that copies nothing.
  pub fn as_single_bytes(&self) -> Option<Bytes> {
    match &*self.parts {
      [] => Some(Bytes::new()),
      [Part::Bytes(bytes)] => Some(bytes.clone()),
      _ => None,
    }
  }

  /// All the bytes, read now.
  pub async fn read(&self) -> Result<Vec<u8>, BlobError> {
    if let Some(bytes) = self.as_single_bytes() {
      return Ok(bytes.to_vec());
    }
    let mut out = Vec::new();
    let capacity = usize::try_from(self.size).map_err(|_| too_large(self.size))?;
    out.try_reserve_exact(capacity).map_err(|_| too_large(self.size))?;
    let mut stream = self.stream();
    while let Some(chunk) = std::future::poll_fn(|cx| stream.as_mut().poll_next(cx)).await {
      out.extend_from_slice(&chunk.map_err(|e| BlobError::of(&e))?);
    }
    Ok(out)
  }

  /// The location of the file this blob is, whole: one file part over
  /// all of the file as it was when the blob was made. `None` for bytes in
  /// memory, a slice of a file, or a join of parts.
  pub fn whole_file(&self) -> Option<&str> {
    match &*self.parts {
      [Part::File(range)] if range.offset == 0 && range.len == range.size => Some(&range.path),
      _ => None,
    }
  }

  /// The locations of the file parts, in order (one per part).
  pub fn file_paths(&self) -> impl Iterator<Item = &str> {
    self.parts.iter().filter_map(|part| match part {
      Part::File(range) => Some(&*range.path),
      Part::Bytes(_) => None,
    })
  }

  /// The bytes of the file parts whose location `pick` takes.
  pub fn file_bytes(&self, pick: impl Fn(&str) -> bool) -> u64 {
    self
      .parts
      .iter()
      .map(|part| match part {
        Part::File(range) if pick(&range.path) => range.len,
        _ => 0,
      })
      .sum()
  }

  /// This blob with the file parts whose location `pick` takes read into
  /// memory now (each checked against its snapshot), the other parts as
  /// they are.
  pub async fn read_files(&self, pick: impl Fn(&str) -> bool) -> Result<Blob, BlobError> {
    let mut parts = Vec::with_capacity(self.parts.len());
    for part in self.parts.iter() {
      match part {
        Part::File(range) if pick(&range.path) => {
          let bytes = Blob::from_parts(vec![part.clone()]).read().await?;
          parts.push(Part::Bytes(bytes.into()));
        }
        _ => parts.push(part.clone()),
      }
    }
    Ok(Blob::from_parts(parts))
  }

  /// Check every file part against its snapshot, reading no byte:
  /// `NotReadable` for a file that changed since the blob was made.
  pub async fn check(&self) -> Result<(), BlobError> {
    for part in self.parts.iter() {
      if let Part::File(range) = part {
        range.check().await.map_err(|e| BlobError::of(&e))?;
      }
    }
    Ok(())
  }

  /// The bytes as a stream: memory parts as they are, file parts in chunks
  /// of at most `BLOB_STREAM_CHUNK_BYTES`, each file opened once. A failed
  /// read of a file part ends the stream with an error carrying its
  /// `BlobError` (`BlobError::of`).
  pub fn stream(&self) -> ByteStream {
    Box::pin(BlobStream { cursor: Some(Cursor { parts: self.parts.clone(), next: 0, open: None }), step: None })
  }
}

fn too_large(size: u64) -> BlobError {
  BlobError::Io(format!("blob: {size} bytes do not fit in memory"))
}

/// Where a blob's stream is: the next part, and the file part being read.
struct Cursor {
  parts: Arc<[Part]>,
  next: usize,
  open: Option<OpenRange>,
}

/// A file part opened for reading, at its next byte.
struct OpenRange {
  reader: SeekableReader,
  remaining: u64,
  path: Arc<str>,
}

type Step = Pin<Box<dyn Future<Output = (Cursor, Option<Result<Bytes, io::Error>>)> + Send>>;

struct BlobStream {
  /// `None` once the stream ended (its end, or an error).
  cursor: Option<Cursor>,
  /// The read in progress, which hands the cursor back.
  step: Option<Step>,
}

impl Stream for BlobStream {
  type Item = Result<Bytes, io::Error>;

  fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
    let this = &mut *self;
    let step = match &mut this.step {
      Some(step) => step,
      None => match this.cursor.take() {
        Some(cursor) => this.step.insert(Box::pin(cursor.advance())),
        None => return Poll::Ready(None),
      },
    };
    match step.as_mut().poll(cx) {
      Poll::Pending => Poll::Pending,
      Poll::Ready((cursor, item)) => {
        this.step = None;
        if matches!(item, Some(Ok(_))) {
          this.cursor = Some(cursor);
        }
        Poll::Ready(item)
      }
    }
  }
}

impl Cursor {
  /// The next chunk, and the cursor after it; `None` at the end.
  async fn advance(mut self) -> (Cursor, Option<Result<Bytes, io::Error>>) {
    loop {
      if let Some(open) = self.open.take() {
        if open.remaining == 0 {
          continue;
        }
        return match open.read_chunk().await {
          Ok((open, chunk)) => {
            self.open = Some(open);
            (self, Some(Ok(chunk)))
          }
          Err(e) => (self, Some(Err(e))),
        };
      }
      let Some(part) = self.parts.get(self.next).cloned() else {
        return (self, None);
      };
      self.next += 1;
      match part {
        Part::Bytes(bytes) if bytes.is_empty() => {}
        Part::Bytes(bytes) => return (self, Some(Ok(bytes))),
        Part::File(range) => match range.open().await {
          Ok(open) => self.open = Some(open),
          Err(e) => return (self, Some(Err(e))),
        },
      }
    }
  }
}

impl FileRange {
  /// Whether the file is as it was when the blob was made: the same size,
  /// and the same modification time where the platform gives one.
  async fn check(&self) -> Result<(), io::Error> {
    let stat = fs::stat(&self.path).await.map_err(|e| not_readable(format!("blob: {e}")))?;
    let mtime_changed = matches!((self.mtime_ms, stat.mtime_ms), (Some(then), Some(now)) if then != now);
    if stat.size != self.size || mtime_changed {
      return Err(not_readable(format!("blob: {} changed after the blob was made", self.path)));
    }
    Ok(())
  }

  /// Check the snapshot and open the file at the range's start.
  async fn open(self) -> Result<OpenRange, io::Error> {
    self.check().await?;
    let path = self.path.clone();
    let open_path = path.clone();
    let offset = self.offset;
    let reader = tokio::task::spawn_blocking(move || -> Result<SeekableReader, io::Error> {
      let mut reader = fs::open_seekable(&open_path).map_err(|e| not_readable(format!("blob: {e}")))?;
      reader.seek(SeekFrom::Start(offset)).map_err(|e| not_readable(format!("blob: read {open_path}: {e}")))?;
      Ok(reader)
    })
    .await
    .map_err(|e| io::Error::other(BlobError::Io(format!("blob: read {path}: {e}"))))??;
    Ok(OpenRange { reader, remaining: self.len, path })
  }
}

impl OpenRange {
  /// The next chunk of the range; a file that ends first is not readable.
  async fn read_chunk(self) -> Result<(OpenRange, Bytes), io::Error> {
    let OpenRange { mut reader, remaining, path } = self;
    // At most one chunk, so within `usize`.
    let want = remaining.min(BLOB_STREAM_CHUNK_BYTES as u64) as usize;
    let read_path = path.clone();
    let (reader, chunk) = tokio::task::spawn_blocking(move || -> Result<(SeekableReader, Vec<u8>), io::Error> {
      let mut chunk = vec![0u8; want];
      match Read::read_exact(&mut reader, &mut chunk) {
        Ok(()) => Ok((reader, chunk)),
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => {
          Err(not_readable(format!("blob: {read_path} is shorter than when the blob was made")))
        }
        Err(e) => Err(not_readable(format!("blob: read {read_path}: {e}"))),
      }
    })
    .await
    .map_err(|e| io::Error::other(BlobError::Io(format!("blob: read {path}: {e}"))))??;
    Ok((OpenRange { reader, remaining: remaining - want as u64, path }, Bytes::from(chunk)))
  }
}
