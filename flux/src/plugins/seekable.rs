//! Carrying a native seekable byte source on a `flux:fs` `file()` object.
//!
//! The byte-source abstraction itself ([`forge::SeekableReader`]) is engine-free
//! and lives in forge. This is the flux-side marshalling: `file()` attaches a
//! `SeekableSource` (an rquickjs class wrapping an opener) to every file it
//! returns, and a native consumer that needs synchronous, seekable, `Send` bytes
//! off the JS thread pulls it back off the object and opens a reader. Audio
//! streaming is the first such consumer (SDL_mixer decodes on its own thread, so
//! its source must be sync + seekable + Send, which the async body methods on
//! `file()` cannot be).
//!
//! The opener is opaque, so each `file()` backend attaches its own reader
//! (plain disk, or a packed trailer's range-read window via forge::fs) while
//! the consumer stays backend-agnostic: whichever `file()` is installed hands
//! out the matching reader.

use std::sync::Arc;

use rquickjs::class::Trace;
use rquickjs::{Class, Ctx, JsLifetime, Object};

use forge::SeekableReader;

/// Opens a fresh reader over the source. Fallible: the open may touch disk or
/// the network. `Send`, so a consumer can run it on its own thread (a video
/// reader opens off the JS thread) as well as here.
pub type SeekableOpener = Arc<dyn Fn() -> Result<SeekableReader, String> + Send + Sync>;

/// The property key the source is stashed under on a `file()` object. Internal;
/// not part of the public `file` surface.
const KEY: &str = "__solSeekable";

/// An opaque handle wrapping a backend-specific opener, attached to a `file()`
/// object so a native consumer can open a seekable reader without knowing
/// whether the file is local or proxied.
#[derive(Trace)]
#[rquickjs::class(rename = "SeekableSource")]
pub struct SeekableSource {
  #[qjs(skip_trace)]
  open: SeekableOpener,
}

// SeekableSource holds no `'js`-bound data (the opener is `'static`), so the
// lifetime remap is the identity. Hand-written rather than derived because the
// boxed `dyn Fn` field is not itself `JsLifetime`.
unsafe impl<'js> JsLifetime<'js> for SeekableSource {
  type Changed<'to> = SeekableSource;
}

impl SeekableSource {
  /// Attach a seekable source to a `file()` object under the internal key.
  pub fn attach<'js>(ctx: &Ctx<'js>, obj: &Object<'js>, open: SeekableOpener) -> rquickjs::Result<()> {
    let instance = Class::instance(ctx.clone(), SeekableSource { open })?;
    crate::plugins::marshal::define_field(obj, KEY, instance)
  }

  /// Pull the seekable source back off a `file()`-like object and open a reader.
  /// Errors if the object carries no source (i.e. is not a `file()`), or if the
  /// open fails.
  pub fn open_from(obj: &Object<'_>) -> Result<SeekableReader, String> {
    Self::opener(obj)?()
  }

  /// The opener itself, for a consumer that opens on another thread. Errors
  /// if the object carries no source (i.e. is not a `file()`).
  pub fn opener(obj: &Object<'_>) -> Result<SeekableOpener, String> {
    let instance: Class<SeekableSource> = obj.get(KEY).map_err(|_| "expected a file() from flux:fs".to_string())?;
    let open = instance.borrow().open.clone();
    Ok(open)
  }
}
