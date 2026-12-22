// The Encoding Standard's `TextEncoder` and `TextDecoder`. The decoder is
// `forge::encoding` (encoding_rs): every encoding and label the standard
// lists, `fatal`, `ignoreBOM` and streaming, for every `BufferSource`. The
// encoder is UTF-8 only, as the standard says, with `encode` and
// `encodeInto`.

use std::cell::RefCell;

use rquickjs::class::{Trace, Tracer};
use rquickjs::function::Opt;
use rquickjs::{Coerced, Ctx, Exception, FromJs, JsLifetime, Object, TypedArray, Value};

use crate::plugins::marshal::{
  buffer_source_bytes, check_buffer, define_field, elements_mut, usv_string, Branded, BufferType, Constructing,
};
use forge::encoding::Decoder;

#[derive(JsLifetime)]
#[rquickjs::class(rename = "TextEncoder")]
pub struct TextEncoder {}

impl<'js> Trace<'js> for TextEncoder {
  fn trace<'a>(&self, _tracer: Tracer<'a, 'js>) {}
}

#[rquickjs::methods]
impl TextEncoder {
  #[qjs(constructor)]
  pub fn new(_new: Constructing<TextEncoder>) -> Self {
    TextEncoder {}
  }

  #[qjs(get, enumerable, configurable)]
  pub fn encoding<'js>(_this: Branded<'js, Self>) -> &'static str {
    "utf-8"
  }

  /// `input` (default "") as a `Uint8Array` of its UTF-8 bytes.
  pub fn encode<'js>(
    _this: Branded<'js, Self>,
    ctx: Ctx<'js>,
    input: Opt<Value<'js>>,
  ) -> rquickjs::Result<TypedArray<'js, u8>> {
    let text = match input.0.filter(|value| !value.is_undefined()) {
      Some(value) => usv_string(&ctx, value)?,
      None => String::new(),
    };
    TypedArray::new(ctx, text.into_bytes())
  }

  /// Encode `source` into `destination` (a `Uint8Array`) in place, as many
  /// whole characters as fit: `{ read, written }`, `read` in UTF-16 code
  /// units of the source, `written` in bytes.
  #[qjs(rename = "encodeInto")]
  pub fn encode_into<'js>(
    _this: Branded<'js, Self>,
    ctx: Ctx<'js>,
    source: Value<'js>,
    destination: Value<'js>,
  ) -> rquickjs::Result<Object<'js>> {
    const API: &str = "TextEncoder.encodeInto";
    let text = usv_string(&ctx, source)?;
    // `[AllowShared] Uint8Array`: shared is fine, resizable is not.
    check_buffer(&ctx, &destination, BufferType::AllowSharedBufferSource, API)?;
    let Ok(destination) = TypedArray::<u8>::from_value(destination) else {
      return Err(Exception::throw_type(&ctx, &format!("{API}: the destination must be a Uint8Array")));
    };
    // A view of a detached buffer has no room: nothing is written, as the
    // Encoding Standard has it (`{ read: 0, written: 0 }`).
    // SAFETY: `destination` is the only borrow of its bytes while `out`
    // lives (`text` is a Rust copy), and no JS runs before its last use.
    let out = unsafe { elements_mut(&destination) }.unwrap_or_default();
    let (read, written) = forge::encoding::encode_into(&text, out);
    let result = Object::new(ctx)?;
    define_field(&result, "read", read)?;
    define_field(&result, "written", written)?;
    Ok(result)
  }
}

#[derive(JsLifetime)]
#[rquickjs::class(rename = "TextDecoder")]
pub struct TextDecoder {
  #[qjs(skip_trace)]
  decoder: RefCell<Decoder>,
}

impl<'js> Trace<'js> for TextDecoder {
  fn trace<'a>(&self, _tracer: Tracer<'a, 'js>) {}
}

/// The boolean member `key` of an options dictionary (`ToBoolean`); `false`
/// when it is absent.
fn flag<'js>(options: Option<&Object<'js>>, key: &str) -> rquickjs::Result<bool> {
  let Some(options) = options else { return Ok(false) };
  let value: Value<'js> = options.get(key)?;
  Ok(Coerced::<bool>::from_js(options.ctx(), value)?.0)
}

/// An options dictionary: `undefined` and `null` are none, another
/// primitive a `TypeError`.
fn dictionary<'js>(ctx: &Ctx<'js>, value: Opt<Value<'js>>, api: &str) -> rquickjs::Result<Option<Object<'js>>> {
  match value.0 {
    None => Ok(None),
    Some(value) if value.is_undefined() || value.is_null() => Ok(None),
    Some(value) => match value.into_object() {
      Some(object) => Ok(Some(object)),
      None => Err(Exception::throw_type(ctx, &format!("{api}: the options must be an object"))),
    },
  }
}

#[rquickjs::methods]
impl TextDecoder {
  /// A decoder for `label` (default "utf-8"): a `RangeError` for a label the
  /// Encoding Standard does not know, and for `replacement`.
  #[qjs(constructor)]
  pub fn new<'js>(
    ctx: Ctx<'js>,
    _new: Constructing<TextDecoder>,
    label: Opt<Value<'js>>,
    options: Opt<Value<'js>>,
  ) -> rquickjs::Result<Self> {
    const API: &str = "TextDecoder";
    let label = match label.0.filter(|value| !value.is_undefined()) {
      Some(value) => Coerced::<String>::from_js(&ctx, value)?.0,
      None => "utf-8".to_string(),
    };
    let options = dictionary(&ctx, options, API)?;
    let fatal = flag(options.as_ref(), "fatal")?;
    let ignore_bom = flag(options.as_ref(), "ignoreBOM")?;
    match Decoder::for_label(&label, fatal, ignore_bom) {
      Some(decoder) => Ok(TextDecoder { decoder: RefCell::new(decoder) }),
      None => Err(Exception::throw_range(&ctx, &format!("{API}: {label:?} is not a supported encoding"))),
    }
  }

  #[qjs(get, enumerable, configurable)]
  pub fn encoding<'js>(this: Branded<'js, Self>) -> String {
    let value = this.borrow().decoder.borrow().name();
    value
  }

  #[qjs(get, enumerable, configurable)]
  pub fn fatal<'js>(this: Branded<'js, Self>) -> bool {
    let value = this.borrow().decoder.borrow().fatal();
    value
  }

  #[qjs(get, enumerable, configurable, rename = "ignoreBOM")]
  pub fn ignore_bom<'js>(this: Branded<'js, Self>) -> bool {
    let value = this.borrow().decoder.borrow().ignore_bom();
    value
  }

  /// Decode `input` (an `AllowSharedBufferSource`: shared buffers too, a
  /// resizable one a `TypeError`; default none). With
  /// `{ stream: true }` the bytes of a character cut off at the end wait for
  /// the next call; otherwise the decoder flushes and starts over. A
  /// malformed sequence is U+FFFD, or a `TypeError` with `fatal`.
  pub fn decode<'js>(
    this: Branded<'js, Self>,
    ctx: Ctx<'js>,
    input: Opt<Value<'js>>,
    options: Opt<Value<'js>>,
  ) -> rquickjs::Result<String> {
    let this = this.borrow();
    const API: &str = "TextDecoder.decode";
    let bytes = match input.0.filter(|value| !value.is_undefined()) {
      Some(value) => match buffer_source_bytes(&ctx, &value, BufferType::AllowSharedBufferSource, API)? {
        Some(bytes) => bytes,
        None => return Err(Exception::throw_type(&ctx, &format!("{API}: the input must be a BufferSource"))),
      },
      None => Vec::new(),
    };
    let options = dictionary(&ctx, options, API)?;
    let stream = flag(options.as_ref(), "stream")?;
    let decoded = this.decoder.borrow_mut().decode(&bytes, stream);
    decoded.map_err(|_| {
      let name = this.decoder.borrow().name();
      Exception::throw_type(&ctx, &format!("{API}: the input is not valid {name}"))
    })
  }
}

pub(crate) fn init_text(ctx: &Ctx<'_>) {
  crate::plugins::js_source::define_class::<TextEncoder>(ctx).expect("define TextEncoder class");
  crate::plugins::js_source::define_class::<TextDecoder>(ctx).expect("define TextDecoder class");
  crate::plugins::marshal::to_string_tag::<TextEncoder>(ctx, "TextEncoder");
  crate::plugins::marshal::to_string_tag::<TextDecoder>(ctx, "TextDecoder");
  crate::standards_plugins::inspect::define_class::<TextEncoder>(ctx, &["encoding"]);
  crate::standards_plugins::inspect::define_class::<TextDecoder>(ctx, &["encoding", "fatal", "ignoreBOM"]);
}
