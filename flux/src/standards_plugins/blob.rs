// The File API's `Blob` and `File` and the XMLHttpRequest standard's
// `FormData`. The classes are plain JS (blob.js: Web IDL's conversions, the
// File subclass, the entry list and its iterators), a per-engine source
// (plugins/js_source.rs) built here over one native, `create`, which makes
// the `BlobHandle` a Blob holds: a `forge::blob::Blob` (immutable parts,
// memory or a file range, read when used) and its type. The handle is no
// global; the source's internals stay in context userdata for the other
// plugins: a body of either type (body.rs), `file().blob()` (file.rs), a
// `ClipboardItem` (clipboard.rs).
//
// A read of a file part that changed since the File was made fails with a
// "NotReadableError" `DOMException`: `throw_blob_error`, the one way a
// `BlobError` reaches JS.

use forge::blob::BlobError;
use forge::multipart::Entry;
use rquickjs::{CatchResultExt, Class, Ctx, Exception, Function, IntoJs, JsLifetime, Object, Value};

use crate::pending::PendingOps;
use crate::plugins::js_error::throw_dom_exception;
use crate::plugins::js_source::{self, include_source, JsSource, SourceTag};
use crate::plugins::marshal::{buffer_source_bytes, define_element, define_field, usv_string, BufferType, OptArg};
use crate::standards_plugins::body::{
  collect_array_buffer, collect_bytes, collect_text, BodyError, BodyFuture, BodyRead, JsArrayBuffer, JsBytes,
};

/// The tag of blob.js's exports; stack frames inside the implementation
/// cite `flux:blob`. Its internals: `handleOf`, `blobFrom`, `fileFrom`,
/// `entriesOf` and `formFrom`.
struct BlobSource;

impl SourceTag for BlobSource {
  const SOURCE: JsSource = include_source!("blob");
}

/// The `DOMException` name a read of a file part that changed (or is gone,
/// or refuses the read) fails with: the File API's.
pub(crate) const NOT_READABLE: &str = "NotReadableError";

/// How a failed blob read reaches JS, the one mapping of `BlobError`: a
/// file part that cannot be read is a "NotReadableError" `DOMException`,
/// any other failure is `other(message)` (`Exception::throw_message`, or
/// `Exception::throw_type` where a standard names a `TypeError`: a body
/// read).
pub(crate) fn throw_blob_error<'js>(
  ctx: &Ctx<'js>,
  error: BlobError,
  other: fn(&Ctx<'js>, &str) -> rquickjs::Error,
) -> rquickjs::Error {
  match error {
    BlobError::NotReadable(message) => throw_dom_exception(ctx, NOT_READABLE, &message),
    BlobError::Io(message) => other(ctx, &message),
  }
}

const GLOBALS: &[&str] = &["Blob", "File", "FormData"];

/// What a Blob holds: the bytes and the type, both immutable.
#[derive(rquickjs::class::Trace, JsLifetime)]
#[rquickjs::class(rename = "BlobHandle")]
pub(crate) struct BlobHandle {
  #[qjs(skip_trace)]
  blob: forge::blob::Blob,
  #[qjs(skip_trace)]
  kind: String,
}

/// A read of a blob's bytes, holding the engine as work in flight until it
/// ends.
fn blob_read<'js>(ctx: &Ctx<'js>, blob: forge::blob::Blob) -> BodyRead<'js> {
  let hold = PendingOps::of(ctx).in_flight("blob read");
  Box::pin(async move {
    let read = blob.read().await.map_err(BodyError::Blob);
    drop(hold);
    read
  })
}

#[rquickjs::methods]
impl BlobHandle {
  #[qjs(get)]
  pub fn size(&self) -> f64 {
    self.blob.size() as f64
  }

  #[qjs(get, rename = "type")]
  pub fn kind(&self) -> String {
    self.kind.clone()
  }

  /// The bytes `start..end` with the type `kind` (normalized here). `start`
  /// and `end` are Web IDL [Clamp] long longs from blob.js, or absent; the
  /// File API's range rule is `forge::blob::Blob::relative_range`.
  pub fn slice<'js>(
    &self,
    ctx: Ctx<'js>,
    start: OptArg<f64>,
    end: OptArg<f64>,
    kind: Value<'js>,
  ) -> rquickjs::Result<BlobHandle> {
    let kind = forge::mime::normalize_blob_type(&usv_string(&ctx, kind)?);
    // A [Clamp] long long is a whole number in the i64 range (2^63 itself
    // saturates, which the clamp to the size makes harmless).
    let (from, to) =
      forge::blob::Blob::relative_range(self.blob.size(), start.0.map(|n| n as i64), end.0.map(|n| n as i64));
    Ok(BlobHandle { blob: self.blob.slice(from, to), kind })
  }

  pub fn bytes<'js>(&self, ctx: Ctx<'js>) -> BodyFuture<'js, JsBytes> {
    collect_bytes(blob_read(&ctx, self.blob.clone()))
  }

  #[qjs(rename = "arrayBuffer")]
  pub fn array_buffer<'js>(&self, ctx: Ctx<'js>) -> BodyFuture<'js, JsArrayBuffer> {
    collect_array_buffer(blob_read(&ctx, self.blob.clone()))
  }

  pub fn text<'js>(&self, ctx: Ctx<'js>) -> BodyFuture<'js, String> {
    collect_text(blob_read(&ctx, self.blob.clone()))
  }

  pub fn stream<'js>(&self, ctx: Ctx<'js>) -> rquickjs::Result<Object<'js>> {
    let pending = PendingOps::of(&ctx);
    crate::standards_plugins::body::byte_stream_readable(&ctx, self.blob.stream(), move || {
      pending.in_flight("blob read")
    })
  }
}

/// `create(parts, type)` for the source: a handle over the parts (each a
/// handle, a string as its UTF-8, or a `BufferSource`, copied) and the type
/// normalized as the File API says.
fn create<'js>(ctx: Ctx<'js>, parts: Vec<Value<'js>>, kind: Value<'js>) -> rquickjs::Result<BlobHandle> {
  let mut blobs = Vec::with_capacity(parts.len());
  for part in parts {
    if let Ok(handle) = Class::<BlobHandle>::from_value(&part) {
      blobs.push(handle.borrow().blob.clone());
    } else if part.is_string() {
      blobs.push(forge::blob::Blob::from_bytes(usv_string(&ctx, part)?.into_bytes()));
    } else if let Some(bytes) = buffer_source_bytes(&ctx, &part, BufferType::BufferSource, "Blob")? {
      blobs.push(forge::blob::Blob::from_bytes(bytes));
    } else {
      return Err(Exception::throw_type(&ctx, "Blob: a part must be a Blob, a BufferSource or a string"));
    }
  }
  let kind = forge::mime::normalize_blob_type(&usv_string(&ctx, kind)?);
  Ok(BlobHandle { blob: forge::blob::Blob::concat(blobs), kind })
}

pub(crate) fn init_blob(ctx: &Ctx<'_>) {
  let deps = Object::new(ctx.clone()).expect("blob deps");
  define_field(&deps, "create", Function::new(ctx.clone(), create).expect("blob create")).expect("blob deps create");
  define_field(&deps, "webidl", crate::standards_plugins::webidl::exports(ctx).expect("the webidl exports"))
    .expect("blob deps");
  let exports = js_source::build(ctx, &BlobSource::SOURCE, (deps,)).catch(ctx).expect("build blob.js");
  js_source::install_globals(ctx, &exports, GLOBALS).catch(ctx).expect("install the blob globals");
  js_source::store_internals::<BlobSource>(ctx, &exports).catch(ctx).expect("store the blob internals");
}

/// The bytes and the type of `value` when it is a `Blob` (a `File` too), by
/// its private brand; `None` for anything else.
pub(crate) fn blob_of<'js>(
  ctx: &Ctx<'js>,
  value: &Value<'js>,
) -> rquickjs::Result<Option<(forge::blob::Blob, String)>> {
  if !value.is_object() {
    return Ok(None);
  }
  let handle: Option<Class<'js, BlobHandle>> = js_source::call::<BlobSource, _>(ctx, "handleOf", (value.clone(),))?;
  Ok(handle.map(|handle| {
    let handle = handle.borrow();
    (handle.blob.clone(), handle.kind.clone())
  }))
}

/// The bytes, the type and the name of a `File`; `None` for anything else
/// (a Blob that is no File included).
pub(crate) fn file_of<'js>(
  ctx: &Ctx<'js>,
  value: &Value<'js>,
) -> rquickjs::Result<Option<(forge::blob::Blob, String, String)>> {
  if !value.is_object() {
    return Ok(None);
  }
  let file: Option<Vec<Value<'js>>> = js_source::call::<BlobSource, _>(ctx, "fileOf", (value.clone(),))?;
  let Some(file) = file else { return Ok(None) };
  let malformed = || Exception::throw_internal(ctx, "blob: a File has no known shape");
  let mut parts = file.into_iter();
  let (Some(handle), Some(name)) = (parts.next(), parts.next()) else {
    return Err(malformed());
  };
  let handle = Class::<BlobHandle>::from_value(&handle).map_err(|_| malformed())?;
  let name: String = usv_string(ctx, name)?;
  let handle = handle.borrow();
  Ok(Some((handle.blob.clone(), handle.kind.clone(), name)))
}

/// A new `Blob` of `blob`'s bytes with the type `content_type` (as given).
pub(crate) fn new_blob<'js>(
  ctx: &Ctx<'js>,
  blob: forge::blob::Blob,
  content_type: &str,
) -> rquickjs::Result<Object<'js>> {
  let handle = Class::instance(ctx.clone(), BlobHandle { blob, kind: content_type.to_string() })?;
  js_source::call::<BlobSource, _>(ctx, "blobFrom", (handle,))
}

/// A new `File` of `blob`'s bytes named `name`, with the type
/// `content_type` (as given) and `lastModified` in ms since the epoch.
pub(crate) fn new_file<'js>(
  ctx: &Ctx<'js>,
  blob: forge::blob::Blob,
  name: &str,
  content_type: &str,
  last_modified_ms: f64,
) -> rquickjs::Result<Object<'js>> {
  let handle = Class::instance(ctx.clone(), BlobHandle { blob, kind: content_type.to_string() })?;
  js_source::call::<BlobSource, _>(ctx, "fileFrom", (handle, name, last_modified_ms))
}

/// The entries of `value` when it is a `FormData`, by its private brand,
/// for the encoder; `None` for anything else.
pub(crate) fn form_data_entries<'js>(ctx: &Ctx<'js>, value: &Value<'js>) -> rquickjs::Result<Option<Vec<Entry>>> {
  if !value.is_object() {
    return Ok(None);
  }
  let entries: Option<Vec<Vec<Value<'js>>>> = js_source::call::<BlobSource, _>(ctx, "entriesOf", (value.clone(),))?;
  let Some(entries) = entries else {
    return Ok(None);
  };
  let malformed = || Exception::throw_internal(ctx, "blob: a FormData entry has no known shape");
  let mut out = Vec::with_capacity(entries.len());
  for entry in entries {
    let mut parts = entry.into_iter();
    let (Some(name), Some(value)) = (parts.next(), parts.next()) else {
      return Err(malformed());
    };
    let name: String = usv_string(ctx, name)?;
    match (Class::<BlobHandle>::from_value(&value), parts.next()) {
      (Ok(handle), Some(filename)) => {
        let handle = handle.borrow();
        out.push(Entry::File {
          name,
          filename: usv_string(ctx, filename)?,
          content_type: handle.kind.clone(),
          blob: handle.blob.clone(),
        });
      }
      (Err(_), None) => out.push(Entry::Text { name, value: usv_string(ctx, value)? }),
      _ => return Err(malformed()),
    }
  }
  Ok(Some(out))
}

/// A new `FormData` of `entries`, each file a `File` as of now.
pub(crate) fn new_form_data<'js>(ctx: &Ctx<'js>, entries: Vec<Entry>) -> rquickjs::Result<Object<'js>> {
  let now = now_ms();
  let list = rquickjs::Array::new(ctx.clone())?;
  for (i, entry) in entries.into_iter().enumerate() {
    let pair = rquickjs::Array::new(ctx.clone())?;
    match entry {
      Entry::Text { name, value } => {
        define_element(&pair, 0, name)?;
        define_element(&pair, 1, value)?;
      }
      Entry::File { name, filename, content_type, blob } => {
        define_element(&pair, 0, name)?;
        define_element(&pair, 1, new_file(ctx, blob, &filename, &content_type, now)?)?;
      }
    }
    define_element(&list, i, pair)?;
  }
  js_source::call::<BlobSource, _>(ctx, "formFrom", (list,))
}

/// The time now in ms since the epoch: a new `File`'s `lastModified`, as
/// the File API says for a file whose time is not known.
pub(crate) fn now_ms() -> f64 {
  std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as f64).unwrap_or(0.0)
}

/// A blob's bytes and type, as a JS `Blob` when it is handed out.
pub(crate) struct JsBlob(pub forge::blob::Blob, pub String);

impl<'js> IntoJs<'js> for JsBlob {
  fn into_js(self, ctx: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
    new_blob(ctx, self.0, &self.1).map(Object::into_value)
  }
}

/// A form's entries, as a JS `FormData` when it is handed out.
pub(crate) struct JsFormData(pub Vec<Entry>);

impl<'js> IntoJs<'js> for JsFormData {
  fn into_js(self, ctx: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
    new_form_data(ctx, self.0).map(Object::into_value)
  }
}

/// The outcome of a native operation over a blob (a file written from
/// one): a read that failed on a changed file rejects with a
/// "NotReadableError" `DOMException`, any other failure with an `Error`
/// (`throw_blob_error`).
pub(crate) struct BlobResult<T>(pub Result<T, BlobError>);

impl<'js, T: IntoJs<'js>> IntoJs<'js> for BlobResult<T> {
  fn into_js(self, ctx: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
    match self.0 {
      Ok(value) => value.into_js(ctx),
      Err(error) => Err(throw_blob_error(ctx, error, Exception::throw_message)),
    }
  }
}
