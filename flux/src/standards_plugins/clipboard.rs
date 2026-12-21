//! `navigator.clipboard` and `ClipboardItem`: the web clipboard, a thin
//! marshalling layer over `ore::clipboard`'s `Session`, the session this
//! engine keeps. The standard shape (`readText`/`writeText`, `read`/`write`
//! over `ClipboardItem`, all promises) with simplified semantics: no
//! permissions model and no clipboard events (a single known app does not
//! ask itself for permission), a `ClipboardItem` over `Blob`s (a Blob, a
//! string, or a promise of one per type, as the standard has it, checked
//! when the item is made), and an image as the one item with the one type
//! `image/png`. `read` reports only that image, never `text/plain`: text
//! stays with `readText`, which resolves "" for an empty or non-text
//! clipboard. Every failure rejects rather than throwing (an async binding
//! never throws synchronously); only the `ClipboardItem` constructor
//! throws. `write` reads the item's Blob before it calls ore. A bitmap a
//! Windows clipboard holds in place of a PNG (ore hands it over as a BMP)
//! is converted to PNG here, through forge's codec.
//!
//! Each call holds the engine as work in flight until it is answered, so
//! `settle` waits on it. Installed from `gui::install` (the clipboard
//! needs the windowing platform's video subsystem), so a headless flux has
//! no `navigator.clipboard` and no `ClipboardItem`: absence is the
//! availability check for text, and `Flux.availability("clipboard-image")`
//! the one for images.

use std::cell::RefCell;
use std::future::Future;
use std::rc::Rc;
use std::sync::Arc;

use ore::availability::{Availability, Facility};
use ore::clipboard::{ClipboardError, Image, ImageFormat, Responder, Session};
use rquickjs::class::Trace;
use rquickjs::promise::Promised;
use rquickjs::{
  Array, CatchResultExt, CaughtError, Class, Ctx, Exception, Function, IntoJs, JsLifetime, Object, Promise, Value,
};
use tokio::sync::{oneshot, Notify};

use crate::plugins::js_error::throw_dom_exception;
use crate::plugins::marshal::{define_element, on_settled, usv_string, Branded, BrandedOrReject, Constructing, OptArg};
use crate::standards_plugins::blob::{blob_of, JsBlob};

/// The one item type `write` takes and `read` reports.
const PNG_TYPE: &str = "image/png";

const READ_TEXT_API: &str = "navigator.clipboard.readText";
const WRITE_TEXT_API: &str = "navigator.clipboard.writeText";
const READ_API: &str = "navigator.clipboard.read";
const WRITE_API: &str = "navigator.clipboard.write";
const ITEM_API: &str = "ClipboardItem";
const GET_TYPE_API: &str = "ClipboardItem.getType";

#[derive(Clone, JsLifetime)]
struct ClipboardState(#[qjs(skip_trace)] Arc<Session>);

/// Store the clipboard session in userdata. Runs at the gui seam, before
/// the clipboard is defined.
pub(crate) fn store_state(ctx: &Ctx<'_>) {
  ctx.store_userdata(ClipboardState(Session::new())).expect("store clipboard state");
}

/// This engine's clipboard session, for the embedder's test verbs and
/// control surface (what the app last wrote); None without the gui.
pub fn session(ctx: &Ctx<'_>) -> Option<Arc<Session>> {
  ctx.userdata::<ClipboardState>().map(|s| s.0.clone())
}

/// Never reach the OS clipboard in this engine: the session's own value
/// is the clipboard (a test host's engine, a render). An image then
/// writes and reads whatever the platform, so the engine reports the
/// facility available in this session. Runs after the gui seam stored the
/// session.
pub fn set_record_only(ctx: &Ctx<'_>) {
  let Some(session) = session(ctx) else {
    return;
  };
  if session.is_record_only() {
    return;
  }
  session.set_record_only();
  crate::availability::set_override(ctx, Facility::ClipboardImage, Availability::Available);
}

/// Define `navigator.clipboard` and the `ClipboardItem` global. Runs after
/// the navigator is installed.
pub(crate) fn init_clipboard(ctx: &Ctx<'_>) {
  crate::plugins::js_source::define_class::<ClipboardItem>(ctx).expect("define ClipboardItem class");
  crate::plugins::marshal::to_string_tag::<ClipboardItem>(ctx, "ClipboardItem");
  crate::standards_plugins::inspect::define_class::<ClipboardItem>(ctx, &["types"]);
  let clipboard = Object::new(ctx.clone()).expect("create navigator.clipboard");
  clipboard
    .set("readText", Function::new(ctx.clone(), read_text).expect("create navigator.clipboard.readText"))
    .expect("set navigator.clipboard.readText");
  clipboard
    .set("writeText", Function::new(ctx.clone(), write_text).expect("create navigator.clipboard.writeText"))
    .expect("set navigator.clipboard.writeText");
  clipboard
    .set("read", Function::new(ctx.clone(), read).expect("create navigator.clipboard.read"))
    .expect("set navigator.clipboard.read");
  clipboard
    .set("write", Function::new(ctx.clone(), write).expect("create navigator.clipboard.write"))
    .expect("set navigator.clipboard.write");
  let navigator: Object = ctx.globals().get("navigator").expect("navigator global");
  navigator.set("clipboard", clipboard).expect("set navigator.clipboard");
}

/// One type of a `ClipboardItem`: its data, a Blob and the Blob's type,
/// once the value given for it settled. Rust data only: a promise given for
/// it is reacted to, never held.
struct Representation {
  settled: RefCell<Option<Settled>>,
  notify: Notify,
}

/// What a representation's value settled to.
#[derive(Clone)]
enum Settled {
  /// A Blob, or a string as the UTF-8 bytes of a Blob of the item's type.
  Data(forge::blob::Blob, String),
  /// The promise rejected.
  Rejected,
  /// The promise fulfilled with a value whose `ToString` threw (a Symbol,
  /// a `toString` that throws): why. A representation holds Rust data
  /// only, so the error is kept as its message, for a `TypeError`.
  NotData(String),
}

impl Representation {
  fn ready(settled: Settled) -> Rc<Representation> {
    Rc::new(Representation { settled: RefCell::new(Some(settled)), notify: Notify::new() })
  }

  fn settle(&self, settled: Settled) {
    *self.settled.borrow_mut() = Some(settled);
    self.notify.notify_waiters();
  }

  /// What the value settled to, once it has.
  async fn settled(&self) -> Settled {
    loop {
      // Made before the check: a settle in between still wakes it.
      let notified = self.notify.notified();
      if let Some(settled) = self.settled.borrow().clone() {
        return settled;
      }
      notified.await;
    }
  }
}

/// A representation's data from a Blob or a string value; `None` for
/// anything else. `kind` is the item's type, a string's Blob type.
fn data_of<'js>(ctx: &Ctx<'js>, value: &Value<'js>, kind: &str) -> rquickjs::Result<Option<Settled>> {
  if let Some((blob, blob_type)) = blob_of(ctx, value)? {
    return Ok(Some(Settled::Data(blob, blob_type)));
  }
  if value.is_string() {
    let bytes = usv_string(ctx, value.clone())?.into_bytes();
    return Ok(Some(Settled::Data(forge::blob::Blob::from_bytes(bytes), kind.to_string())));
  }
  Ok(None)
}

/// The data of a representation's fulfilled value, converted as Web IDL
/// converts it to `(DOMString or Blob)`: a Blob as it is, anything else
/// through `ToString` (42 as "42") as the UTF-8 bytes of a Blob of the
/// item's type; a `ToString` that throws is why.
fn fulfilled_data<'js>(ctx: &Ctx<'js>, value: Value<'js>, kind: &str) -> Settled {
  match argument(ctx, blob_of(ctx, &value)) {
    Ok(Some((blob, blob_type))) => return Settled::Data(blob, blob_type),
    Ok(None) => {}
    Err(message) => return Settled::NotData(message),
  }
  match argument(ctx, usv_string(ctx, value)) {
    Ok(text) => Settled::Data(forge::blob::Blob::from_bytes(text.into_bytes()), kind.to_string()),
    Err(message) => Settled::NotData(message),
  }
}

/// `value` as a promise, as Web IDL converts a `Promise<T>`: a promise as
/// it is, anything else as a new promise resolved with it. Resolution
/// reads a thenable's `then` once, in the engine's own way, and a `then`
/// that throws (its getter or its call) rejects the promise; a value that
/// is no thenable fulfills it.
fn promise_of<'js>(ctx: &Ctx<'js>, value: &Value<'js>) -> rquickjs::Result<Promise<'js>> {
  if let Some(promise) = value.as_promise() {
    return Ok(promise.clone());
  }
  let (promise, resolve, _reject) = ctx.promise()?;
  resolve.call::<_, ()>((value.clone(),))?;
  Ok(promise)
}

/// `ClipboardItem`: a MIME type to a Blob each, given as a Blob, a string
/// or a promise of one. Holds only Rust data (see flux/CLAUDE.md,
/// "Persistent handles and classes").
#[derive(JsLifetime)]
#[rquickjs::class(rename = "ClipboardItem")]
pub struct ClipboardItem {
  #[qjs(skip_trace)]
  entries: Vec<(String, Rc<Representation>)>,
}

impl<'js> Trace<'js> for ClipboardItem {
  fn trace<'a>(&self, _tracer: rquickjs::class::Tracer<'a, 'js>) {}
}

#[rquickjs::methods]
impl ClipboardItem {
  /// `new ClipboardItem({ "image/png": blob })`: a Blob (its bytes shared,
  /// never copied), a string (its UTF-8, as a Blob of the item's type), or
  /// a promise of either, per type (any other value is a promise resolved
  /// with it, as Web IDL converts one, its value then converted as
  /// `fulfilled_data` says); any type string is taken. Throws a `TypeError` for
  /// a non-object, an empty record, or a type that is not valid text (a
  /// lone surrogate).
  #[qjs(constructor)]
  pub fn new<'js>(
    ctx: Ctx<'js>,
    _new: Constructing<ClipboardItem>,
    record: OptArg<Value<'js>>,
  ) -> rquickjs::Result<Self> {
    let not_a_record =
      || Exception::throw_type(&ctx, &format!("new {ITEM_API}: pass an object mapping a MIME type to a Blob"));
    let Some(record) = record.0.as_ref().and_then(Value::as_object) else {
      return Err(not_a_record());
    };
    let mut entries = Vec::new();
    // The keys as JS strings, converted by length and validated: a key read
    // as a Rust string straight from its atom is cut at a NUL and not
    // checked for UTF-8. The value is read with the JS key itself.
    for key in record.keys::<rquickjs::String<'js>>() {
      let key = key?;
      let Ok(kind) = key.to_string() else {
        return Err(Exception::throw_type(&ctx, &format!("new {ITEM_API}: a type must be valid text")));
      };
      let value: Value<'js> = record.get(key)?;
      let representation = match data_of(&ctx, &value, &kind)? {
        Some(settled) => Representation::ready(settled),
        None => {
          let promise = promise_of(&ctx, &value)?;
          let pending = Rc::new(Representation { settled: RefCell::new(None), notify: Notify::new() });
          let target = pending.clone();
          let promised_kind = kind.clone();
          on_settled(&ctx, promise, move |ctx, outcome| {
            let settled = match outcome {
              Ok(value) => fulfilled_data(&ctx, value, &promised_kind),
              Err(_) => Settled::Rejected,
            };
            target.settle(settled);
          })?;
          pending
        }
      };
      entries.push((kind, representation));
    }
    if entries.is_empty() {
      return Err(not_a_record());
    }
    Ok(ClipboardItem { entries })
  }

  /// The item's types, a frozen array, in the record's order.
  #[qjs(get, enumerable, configurable)]
  pub fn types<'js>(this: Branded<'js, Self>, ctx: Ctx<'js>) -> rquickjs::Result<Array<'js>> {
    let this = this.borrow();
    let types = Array::new(ctx.clone())?;
    for (i, (kind, _)) in this.entries.iter().enumerate() {
      define_element(&types, i, kind.as_str())?;
    }
    let object: Object = ctx.globals().get("Object")?;
    let freeze: Function = object.get("freeze")?;
    freeze.call::<_, ()>((types.clone(),))?;
    Ok(types)
  }

  /// `getType(type)`: a promise of the type's Blob (a Blob value's own
  /// type, a string's the item's), once its value settled. Rejected with a
  /// `TypeError` for a type that is not a string or a value with no
  /// string form, and with a "NotFoundError"
  /// `DOMException` for a type the item does not hold or whose promise
  /// rejected. Never throws.
  #[qjs(rename = "getType")]
  pub(crate) fn get_type<'js>(
    this: BrandedOrReject<'js, Self>,
    ctx: Ctx<'js>,
    kind: OptArg<Value<'js>>,
  ) -> rquickjs::Result<Promised<impl Future<Output = Answer<JsBlob>> + use<'js>>> {
    // A failed brand check rejects, as every failure here does.
    let found = match this.0 {
      Err(_) => Err(Failure::Argument("Illegal invocation".to_string())),
      Ok(this) => match string_argument(&ctx, kind.0) {
        Ok(kind) => match this.borrow().entries.iter().find(|(held, _)| *held == kind) {
          Some((_, representation)) => Ok((kind, representation.clone())),
          None => Err(Failure::Dom(NOT_FOUND, format!("the item holds no {kind}"))),
        },
        Err(message) => Err(Failure::Argument(format!("the type {message}"))),
      },
    };
    Ok(Promised(async move {
      let result = match found {
        Ok((kind, representation)) => match representation.settled().await {
          Settled::Data(blob, blob_type) => Ok(JsBlob(blob, blob_type)),
          Settled::Rejected => Err(Failure::Dom(NOT_FOUND, format!("the promise for {kind} rejected"))),
          Settled::NotData(why) => Err(Failure::Argument(not_data(&kind, &why))),
        },
        Err(failure) => Err(failure),
      };
      Answer { api: GET_TYPE_API, result }
    }))
  }
}

/// The `DOMException` names a call rejects with beside the clipboard's own.
const NOT_FOUND: &str = "NotFoundError";
const NOT_ALLOWED: &str = "NotAllowedError";

/// Why a representation's promise gave no data: its value does not
/// convert to a string.
fn not_data(kind: &str, why: &str) -> String {
  format!("the value the promise for {kind} resolved with does not convert to a string: {why}")
}

/// Why a call rejects: an argument the API does not take (a `TypeError`),
/// a `DOMException` of a standard's name, or the session's answer.
enum Failure {
  Argument(String),
  Dom(&'static str, String),
  Clipboard(ClipboardError),
}

/// A settled call: the value, or a rejection named for why it failed,
/// its message prefixed with the API name.
pub(crate) struct Answer<T> {
  api: &'static str,
  result: Result<T, Failure>,
}

impl<'js, T: IntoJs<'js>> IntoJs<'js> for Answer<T> {
  fn into_js(self, ctx: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
    let api = self.api;
    let error = match self.result {
      Ok(value) => return value.into_js(ctx),
      Err(Failure::Argument(message)) => return Err(Exception::throw_type(ctx, &format!("{api}: {message}"))),
      Err(Failure::Dom(name, message)) => return Err(throw_dom_exception(ctx, name, &format!("{api}: {message}"))),
      Err(Failure::Clipboard(error)) => error,
    };
    let message = format!("{api}: {error}");
    match error {
      ClipboardError::Unavailable => Err(throw_dom_exception(ctx, "NotSupportedError", &message)),
      ClipboardError::NotPng => Err(Exception::throw_type(ctx, &message)),
      ClipboardError::Failed(_) => Err(Exception::throw_message(ctx, &message)),
    }
  }
}

/// What `read` resolves to: no item, or one holding the PNG.
struct Items(Option<Arc<[u8]>>);

impl<'js> IntoJs<'js> for Items {
  fn into_js(self, ctx: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
    let items = Array::new(ctx.clone())?;
    if let Some(png) = self.0 {
      let blob = forge::blob::Blob::from_bytes(forge::stream::Bytes::from_owner(png));
      let representation = Representation::ready(Settled::Data(blob, PNG_TYPE.to_string()));
      define_element(
        &items,
        0,
        Class::instance(ctx.clone(), ClipboardItem { entries: vec![(PNG_TYPE.to_string(), representation)] })?,
      )?;
    }
    Ok(items.into_value())
  }
}

/// Hand `call` (or the argument error that stops it) to the session, the
/// engine held as work in flight from here until the answer, which `map`
/// turns into the call's value.
fn ask<T, U, C, M>(
  ctx: &Ctx<'_>,
  api: &'static str,
  call: Result<C, String>,
  map: M,
) -> Promised<impl Future<Output = Answer<U>>>
where
  T: Send + 'static,
  C: FnOnce(&Arc<Session>, Responder<T>),
  M: FnOnce(T) -> Result<U, Failure>,
{
  let hold = crate::pending::PendingOps::of(ctx).in_flight("clipboard");
  let (tx, rx) = oneshot::channel();
  let respond: Responder<T> = Box::new(move |result| {
    tx.send(result).ok();
  });
  let stopped = match (call, session(ctx)) {
    (Err(message), _) => Some(Failure::Argument(message)),
    (Ok(_), None) => {
      Some(Failure::Clipboard(ClipboardError::Failed("no clipboard session in this engine".to_string())))
    }
    (Ok(call), Some(session)) => {
      call(&session, respond);
      None
    }
  };
  Promised(async move {
    let result = match stopped {
      Some(failure) => Err(failure),
      None => rx
        .await
        .unwrap_or_else(|_| Err(ClipboardError::Failed("the platform did not answer".to_string())))
        .map_err(Failure::Clipboard)
        .and_then(map),
    };
    drop(hold);
    Answer { api, result }
  })
}

/// `readText()`: the clipboard's text, "" when it holds none.
fn read_text(ctx: Ctx<'_>) -> rquickjs::Result<Promised<impl Future<Output = Answer<String>>>> {
  let call = Ok(|session: &Arc<Session>, respond: Responder<String>| session.read_text(respond));
  Ok(ask(&ctx, READ_TEXT_API, call, Ok))
}

/// `writeText(text)`: the clipboard holds `text` from now on.
fn write_text<'js>(
  ctx: Ctx<'js>,
  text: OptArg<Value<'js>>,
) -> rquickjs::Result<Promised<impl Future<Output = Answer<()>>>> {
  let text = string_argument(&ctx, text.0).map_err(|message| format!("text {message}"));
  let call = text.map(|text| move |session: &Arc<Session>, respond: Responder<()>| session.write_text(text, respond));
  Ok(ask(&ctx, WRITE_TEXT_API, call, Ok))
}

/// `read()`: the clipboard's image as one item, or no item.
fn read(ctx: Ctx<'_>) -> rquickjs::Result<Promised<impl Future<Output = Answer<Items>>>> {
  let call = Ok(|session: &Arc<Session>, respond: Responder<Option<Image>>| session.read_image(respond));
  Ok(ask(&ctx, READ_API, call, |image| as_png(image).map(Items)))
}

/// `write(items)`: the clipboard holds the one item's PNG from now on, its
/// Blob read first (a promise of it awaited).
fn write<'js>(
  ctx: Ctx<'js>,
  items: OptArg<Value<'js>>,
) -> rquickjs::Result<Promised<impl Future<Output = Answer<()>>>> {
  let representation = one_png(&ctx, items.0);
  let session = session(&ctx);
  let hold = crate::pending::PendingOps::of(&ctx).in_flight("clipboard");
  Ok(Promised(async move {
    let result = write_png(representation, session).await;
    drop(hold);
    Answer { api: WRITE_API, result }
  }))
}

/// Read the item's PNG and hand it to the session.
async fn write_png(
  representation: Result<Rc<Representation>, String>,
  session: Option<Arc<Session>>,
) -> Result<(), Failure> {
  let representation = representation.map_err(Failure::Argument)?;
  let blob = match representation.settled().await {
    Settled::Data(blob, _) => blob,
    Settled::Rejected => return Err(Failure::Dom(NOT_ALLOWED, format!("the promise for {PNG_TYPE} rejected"))),
    Settled::NotData(why) => return Err(Failure::Argument(not_data(PNG_TYPE, &why))),
  };
  let png: Arc<[u8]> = match blob.read().await {
    Ok(bytes) => bytes.into(),
    Err(forge::blob::BlobError::NotReadable(message)) => {
      return Err(Failure::Dom(crate::standards_plugins::blob::NOT_READABLE, message))
    }
    Err(forge::blob::BlobError::Io(message)) => return Err(Failure::Clipboard(ClipboardError::Failed(message))),
  };
  let Some(session) = session else {
    return Err(Failure::Clipboard(ClipboardError::Failed("no clipboard session in this engine".to_string())));
  };
  let (tx, rx) = oneshot::channel();
  session.write_image(
    png,
    Box::new(move |result| {
      tx.send(result).ok();
    }),
  );
  rx.await
    .unwrap_or_else(|_| Err(ClipboardError::Failed("the platform did not answer".to_string())))
    .map_err(Failure::Clipboard)
}

/// The PNG representation of `items`, an array of exactly one
/// `ClipboardItem` with the one type `image/png`; the error says what else
/// it is. Reading the array can run script (an index getter), so every
/// read goes through `argument` and a throw becomes the error.
fn one_png<'js>(ctx: &Ctx<'js>, items: Option<Value<'js>>) -> Result<Rc<Representation>, String> {
  let Some(items) = items.as_ref().and_then(Value::as_array) else {
    return Err(format!("pass an array of one ClipboardItem holding {PNG_TYPE}"));
  };
  // The length as a number: `Array::len` asserts an int32, and a script's
  // array can be longer (`new Array(2 ** 31)`).
  let length: f64 = argument(ctx, items.as_object().get("length"))?;
  if length != 1.0 {
    return Err(format!("pass exactly one ClipboardItem, got {length}"));
  }
  let item: Value<'js> = argument(ctx, items.get(0))?;
  let Ok(item) = Class::<ClipboardItem>::from_value(&item) else {
    return Err("the item must be a ClipboardItem".to_string());
  };
  let item = item.borrow();
  match item.entries.as_slice() {
    [(kind, representation)] if kind == PNG_TYPE => Ok(representation.clone()),
    entries => {
      let types: Vec<&str> = entries.iter().map(|(kind, _)| kind.as_str()).collect();
      Err(format!("the item must hold the one type {PNG_TYPE}, it holds {}", types.join(", ")))
    }
  }
}

/// A string argument, or why it is not one ("must be a string", or why
/// it does not convert: a lone surrogate is no UTF-8).
fn string_argument<'js>(ctx: &Ctx<'js>, value: Option<Value<'js>>) -> Result<String, String> {
  let Some(text) = value.as_ref().and_then(Value::as_string) else {
    return Err("must be a string".to_string());
  };
  argument(ctx, text.to_string()).map_err(|e| format!("is not valid text: {e}"))
}

/// What reading an argument gave, or the message of what went wrong: a
/// conversion error, or what a script threw, taken off the context so it
/// does not leak into the next call.
fn argument<'js, T>(ctx: &Ctx<'js>, result: rquickjs::Result<T>) -> Result<T, String> {
  let result = result.catch(ctx).map_err(|error| match error {
    CaughtError::Exception(exception) => exception.message().unwrap_or_else(|| "reading it threw".to_string()),
    CaughtError::Value(_) => "reading it threw".to_string(),
    CaughtError::Error(error) => error.to_string(),
  });
  // Reading the thrown error's message can run a getter that throws again.
  if ctx.has_exception() {
    drop(ctx.catch());
  }
  result
}

/// The clipboard's image as PNG bytes: a BMP (a Windows bitmap, or one a
/// test put) re-encoded through forge's codec, its pixels as they are.
fn as_png(image: Option<Image>) -> Result<Option<Arc<[u8]>>, Failure> {
  let Some(image) = image else {
    return Ok(None);
  };
  match image.format {
    ImageFormat::Png => Ok(Some(image.bytes)),
    ImageFormat::Bmp => {
      let failed = |e: String| {
        Failure::Clipboard(ClipboardError::Failed(format!("the clipboard's bitmap could not be converted to PNG: {e}")))
      };
      let decoded = forge::image::decode(&image.bytes, false).map_err(failed)?;
      let png = forge::image::encode_png(&decoded.data, decoded.width, decoded.height, false).map_err(failed)?;
      Ok(Some(png.into()))
    }
  }
}
