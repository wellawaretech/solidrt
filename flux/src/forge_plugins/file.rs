use rquickjs::object::Accessor;
use rquickjs::{function::MutFn, promise::Promised, Ctx, Exception, Function, IntoJs, Object, TypedArray, Value};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use crate::pending::PendingOps;
use crate::plugins::marshal::{bool_opt, define_field, string_opt, with_in_flight, CopyBytes, OptArg};
use crate::plugins::seekable::SeekableSource;
use crate::plugins::value::Neutral;
use crate::standards_plugins::blob::{blob_of, new_file, now_ms, BlobResult};
use crate::standards_plugins::body::{attach_body, JsBytes};
use forge::blob::BlobError;
use forge::fs;

// Marshalling for the `file()` reference: forward to the engine-free
// `forge::fs` disk operations and encode their results back to JS.

/// A write/append payload: bytes, or a blob streamed to the file in Rust.
enum Payload {
  Bytes(Vec<u8>),
  Blob(forge::blob::Blob),
}

/// Decode a write/append payload: a string (UTF-8 bytes), a Uint8Array, or
/// a Blob.
fn payload<'js>(data: &Value<'js>, what: &str) -> rquickjs::Result<Payload> {
  let ctx = data.ctx();
  if let Some(s) = data.as_string() {
    Ok(Payload::Bytes(s.to_string()?.into_bytes()))
  } else if let Ok(ta) = TypedArray::<u8>::from_value(data.clone()) {
    Ok(Payload::Bytes(ta.copy_bytes()))
  } else if let Some((blob, _)) = blob_of(ctx, data)? {
    Ok(Payload::Blob(blob))
  } else {
    Err(Exception::throw_message(ctx, &format!("{what}: data must be a string, a Uint8Array or a Blob")))
  }
}

/// A file's failure as a blob read's: a changed source file is not readable.
fn stream_error(error: std::io::Error) -> BlobError {
  BlobError::of(&error)
}

/// What `blob()` resolves to: a `File` over the file's bytes, as of the
/// snapshot.
struct JsFile {
  blob: forge::blob::Blob,
  name: String,
  kind: String,
  last_modified_ms: f64,
}

impl<'js> IntoJs<'js> for JsFile {
  fn into_js(self, ctx: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
    new_file(ctx, self.blob, &self.name, &self.kind, self.last_modified_ms).map(Object::into_value)
  }
}

/// The name of a `file()` or `dir()` reference: the given name, or the
/// location's display name, resolved on the first read and kept (a content
/// URI asks its provider for it).
pub(crate) struct LazyName {
  path: Rc<String>,
  cache: RefCell<Option<String>>,
}

impl LazyName {
  fn get(&self) -> String {
    self.cache.borrow_mut().get_or_insert_with(|| fs::display_name(&self.path)).clone()
  }
}

fn build_file<'js>(ctx: Ctx<'js>, path: String) -> rquickjs::Result<Object<'js>> {
  build_file_named(ctx, path, None)
}

/// The `file()` reference, with `name` the name to show for it: given by a
/// dialog that picked it (a content provider's display name), otherwise
/// what the location itself says (`forge::fs::display_name`), read on the
/// first access since a content URI asks its provider for it.
pub(crate) fn build_file_named<'js>(
  ctx: Ctx<'js>,
  path: String,
  name: Option<String>,
) -> rquickjs::Result<Object<'js>> {
  let path = Rc::new(path);
  let obj = Object::new(ctx.clone())?;
  define_field(&obj, "path", path.as_ref().clone())?;
  let lazy_name = attach_name(&obj, path.clone(), name)?;

  let pending = PendingOps::of(&ctx);

  // Body methods read from disk on each call (not consume-once).
  let path_for_body = path.clone();
  let pending_for_body = pending.clone();
  attach_body(
    &ctx,
    &obj,
    move || {
      let path = path_for_body.clone();
      let hold = pending_for_body.in_flight("file read");
      async move {
        let r = fs::read(&path).await;
        drop(hold);
        r
      }
    },
    false,
  )?;

  let exists_fn = Function::new(
    ctx.clone(),
    MutFn::from({
      let path = path.clone();
      move |ctx: Ctx<'_>| -> rquickjs::Result<Promised<_>> {
        let path = path.clone();
        Ok(with_in_flight(&ctx, "file", async move { Ok::<bool, String>(fs::file_exists(&path).await) }))
      }
    }),
  )?;
  define_field(&obj, "exists", exists_fn)?;

  let stat_fn = Function::new(
    ctx.clone(),
    MutFn::from({
      let path = path.clone();
      move |ctx: Ctx<'_>| -> rquickjs::Result<Promised<_>> {
        let path = path.clone();
        Ok(with_in_flight(&ctx, "file", async move { fs::stat(&path).await.map(|s| Neutral(s.into())) }))
      }
    }),
  )?;
  define_field(&obj, "stat", stat_fn)?;

  // Ranged read: `read(offset, length)` resolves to a Uint8Array of exactly
  // `length` bytes (a range past end-of-file rejects; clamp against stat size).
  let read_fn = Function::new(
    ctx.clone(),
    MutFn::from({
      let path = path.clone();
      move |ctx: Ctx<'_>, offset: f64, length: f64| -> rquickjs::Result<Promised<_>> {
        if offset < 0.0 || offset.fract() != 0.0 || length < 0.0 || length.fract() != 0.0 {
          return Err(Exception::throw_message(&ctx, "read: offset and length must be non-negative integers"));
        }
        let (offset, length) = (offset as u64, length as u64);
        let path = path.clone();
        Ok(with_in_flight(&ctx, "file", async move { fs::read_range(&path, offset, length).await.map(JsBytes) }))
      }
    }),
  )?;
  define_field(&obj, "read", read_fn)?;

  // blob({ type }): a File over the file as it is now (one stat), read
  // only when it is used; a read after the file changed is not readable.
  let blob_fn = Function::new(
    ctx.clone(),
    MutFn::from({
      let path = path.clone();
      move |ctx: Ctx<'_>, options: OptArg<Object<'_>>| -> rquickjs::Result<Promised<_>> {
        let kind = match &options.0 {
          Some(opts) => string_opt(opts.ctx(), opts, "type", "blob")?.unwrap_or_default(),
          None => String::new(),
        };
        let kind = forge::mime::normalize_blob_type(&kind);
        let name = lazy_name.get();
        let path = path.clone();
        Ok(with_in_flight(&ctx, "file", async move {
          let (blob, stat) = forge::blob::Blob::from_file(&path).await?;
          let last_modified_ms = stat.mtime_ms.map_or_else(now_ms, |ms| ms as f64);
          Ok(JsFile { blob, name, kind, last_modified_ms })
        }))
      }
    }),
  )?;
  define_field(&obj, "blob", blob_fn)?;

  // write(data, { atomic, private }): in place, or through a temporary file
  // renamed over the target; as it was, or for its owner alone. A Blob is
  // copied to the file part by part, never through JS (`fs::write_blob`).
  let write_fn = Function::new(
    ctx.clone(),
    MutFn::from({
      let path = path.clone();
      move |ctx: Ctx<'_>, data: Value<'_>, options: OptArg<Object<'_>>| -> rquickjs::Result<Promised<_>> {
        let data = payload(&data, "write")?;
        let options = match &options.0 {
          Some(opts) => fs::WriteOptions {
            atomic: bool_opt(opts.ctx(), opts, "atomic", "write")?.unwrap_or(false),
            private: bool_opt(opts.ctx(), opts, "private", "write")?.unwrap_or(false),
          },
          None => fs::WriteOptions::default(),
        };
        let path = path.clone();
        let hold = PendingOps::of(&ctx).in_flight("file");
        Ok(Promised(async move {
          let written = match data {
            Payload::Bytes(bytes) => fs::write(&path, &bytes, options).await.map_err(BlobError::Io),
            Payload::Blob(blob) => fs::write_blob(&path, &blob, options).await.map_err(stream_error),
          };
          drop(hold);
          BlobResult(written)
        }))
      }
    }),
  )?;
  define_field(&obj, "write", write_fn)?;

  let remove_fn = Function::new(
    ctx.clone(),
    MutFn::from({
      let path = path.clone();
      move |ctx: Ctx<'_>| -> rquickjs::Result<Promised<_>> {
        let path = path.clone();
        Ok(with_in_flight(&ctx, "file", async move { fs::remove(&path).await }))
      }
    }),
  )?;
  define_field(&obj, "remove", remove_fn)?;

  let rename_fn = Function::new(
    ctx.clone(),
    MutFn::from({
      let path = path.clone();
      move |ctx: Ctx<'_>, to: String| -> rquickjs::Result<Promised<_>> {
        let path = path.clone();
        Ok(with_in_flight(&ctx, "file", async move { fs::rename(&path, &to).await }))
      }
    }),
  )?;
  define_field(&obj, "rename", rename_fn)?;

  let append_fn = Function::new(
    ctx.clone(),
    MutFn::from({
      let path = path.clone();
      move |ctx: Ctx<'_>, data: Value<'_>| -> rquickjs::Result<Promised<_>> {
        let data = payload(&data, "append")?;
        let path = path.clone();
        let hold = PendingOps::of(&ctx).in_flight("file");
        Ok(Promised(async move {
          let appended = match data {
            Payload::Bytes(bytes) => fs::append(&path, &bytes).await.map_err(BlobError::Io),
            Payload::Blob(blob) => fs::append_blob(&path, &blob).await.map_err(stream_error),
          };
          drop(hold);
          BlobResult(appended)
        }))
      }
    }),
  )?;
  define_field(&obj, "append", append_fn)?;

  // Carry a native seekable source so a consumer that needs sync, seekable bytes
  // off the JS thread (audio streaming) can open the file on demand. The opener
  // resolves through forge::fs, so a packed asset hands out a range-read window
  // into the exe instead of a plain disk file.
  let path_for_open = path.as_ref().clone();
  SeekableSource::attach(&ctx, &obj, Arc::new(move || fs::open_seekable(&path_for_open)))?;

  Ok(obj)
}

/// The lazy `name` of a `file()` or `dir()` reference (see `LazyName`), and
/// the name itself for the reference's own methods.
pub(crate) fn attach_name<'js>(
  obj: &Object<'js>,
  path: Rc<String>,
  name: Option<String>,
) -> rquickjs::Result<Rc<LazyName>> {
  let lazy = Rc::new(LazyName { path, cache: RefCell::new(name) });
  let getter = MutFn::from({
    let lazy = lazy.clone();
    move || -> String { lazy.get() }
  });
  obj.prop("name", Accessor::new_get(getter).enumerable())?;
  Ok(lazy)
}

pub(crate) fn file_fn<'js>(ctx: &Ctx<'js>) -> rquickjs::Result<Function<'js>> {
  Function::new(ctx.clone(), build_file)
}
