//! The W3C Web Cryptography API: the `crypto` global with
//! `getRandomValues`, `randomUUID` and `subtle`, and the `Crypto`,
//! `SubtleCrypto` and `CryptoKey` interfaces. The classes are plain JS
//! (crypto.js, a per-engine source: Web IDL's conversions, the
//! normalization of an algorithm, the CryptoKey and the promises) over the
//! natives built here, which only marshal: the operations, the table the
//! normalization reads and the key material are `forge::crypto`'s. A key's
//! material stays native, in a `CryptoKeyHandle` a CryptoKey holds in a
//! private field; the handle is no global and never reaches app code.
//!
//! The natives run at once, on the JS thread: every operation is short
//! (one signature, one digest), so crypto.js returns a promise that is
//! settled already, and every failure, a Web IDL conversion included,
//! rejects it. `throw_crypto` is the one way a `CryptoError` reaches JS: a
//! `TypeError` for `Type`, else a `DOMException` of the standard's name
//! ("NotSupportedError", "DataError", ...), its message prefixed with the
//! method ("SubtleCrypto.importKey: ...").

use forge::crypto::{
  self as core, AlgorithmParams, CryptoError, KeyData, KeyFormat, KeyUsage, KeyUsages, Operation, Zeroizing,
};
use forge::Value as Neutral;
use rquickjs::{
  ArrayBuffer, CatchResultExt, Class, Ctx, Exception, Function, IntoJs, JsLifetime, Object, TypedArray, Value,
};

use crate::plugins::js_error::{dom_exception_constructor, throw_dom_exception};
use crate::plugins::js_source::{self, include_source, JsSource, SourceTag};
use crate::plugins::marshal::{array_of, bytes, bytes_mut, define_field, JsArray};
use crate::plugins::value::Neutral as JsNeutral;

/// The tag of crypto.js's exports; stack frames inside it cite
/// `flux:crypto`. It has no internals: nothing in Rust calls into it.
struct CryptoSource;

impl SourceTag for CryptoSource {
  const SOURCE: JsSource = include_source!("crypto");
}

const GLOBALS: &[&str] = &["Crypto", "SubtleCrypto", "CryptoKey"];

/// The method names errors are prefixed with.
const GET_RANDOM_VALUES: &str = "Crypto.getRandomValues";
const RANDOM_UUID: &str = "Crypto.randomUUID";
const DIGEST: &str = "SubtleCrypto.digest";
const GENERATE_KEY: &str = "SubtleCrypto.generateKey";
const IMPORT_KEY: &str = "SubtleCrypto.importKey";
const EXPORT_KEY: &str = "SubtleCrypto.exportKey";
const SIGN: &str = "SubtleCrypto.sign";
const VERIFY: &str = "SubtleCrypto.verify";

/// The keys of a normalized algorithm record (crypto.js `normalize`).
const NAME: &str = "name";
const NAMED_CURVE: &str = "namedCurve";
const HASH: &str = "hash";
const LENGTH: &str = "length";

/// A key's material, what a CryptoKey holds.
#[derive(rquickjs::class::Trace, JsLifetime)]
#[rquickjs::class(rename = "CryptoKeyHandle")]
pub(crate) struct KeyHandle {
  #[qjs(skip_trace)]
  key: core::Key,
}

#[rquickjs::methods]
impl KeyHandle {
  #[qjs(get, rename = "type")]
  pub fn kind(&self) -> &'static str {
    self.key.key_type().name()
  }

  #[qjs(get)]
  pub fn extractable(&self) -> bool {
    self.key.extractable()
  }

  /// The key's algorithm as a fresh object (CryptoKey caches it).
  #[qjs(get)]
  pub fn algorithm(&self) -> JsNeutral {
    JsNeutral(self.key.algorithm().into())
  }

  /// The key's usages as a fresh array (CryptoKey caches it).
  #[qjs(get)]
  pub fn usages(&self) -> JsArray<&'static str> {
    JsArray(self.key.usages().iter().map(KeyUsage::name).collect())
  }
}

/// `error` as the exception the standard names, its message prefixed with
/// `api`.
fn throw_crypto(ctx: &Ctx<'_>, api: &str, error: CryptoError) -> rquickjs::Error {
  let message = format!("{api}: {}", error.message());
  match error.dom_exception_name() {
    Some(name) => throw_dom_exception(ctx, name, &message),
    None => Exception::throw_type(ctx, &message),
  }
}

/// Bytes as the `ArrayBuffer` an operation resolves to: a digest or a
/// signature handed over as they are, or an export copied into the buffer
/// and wiped (a private or secret key's bytes are its key).
enum CryptoBytes {
  Plain(Vec<u8>),
  Secret(Zeroizing<Vec<u8>>),
}

impl<'js> IntoJs<'js> for CryptoBytes {
  fn into_js(self, ctx: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
    let buffer = match self {
      CryptoBytes::Plain(bytes) => ArrayBuffer::new(ctx.clone(), bytes),
      CryptoBytes::Secret(bytes) => ArrayBuffer::new_copy(ctx.clone(), &bytes[..]),
    };
    buffer.map(|buffer| buffer.into_value())
  }
}

/// An exported JSON Web Key as the object `exportKey` resolves to: the
/// members that are present, in lexicographic order (the order Web IDL
/// converts a dictionary in). The private members are read in place and
/// wiped when the key drops.
struct JsJwk(core::Jwk);

impl<'js> IntoJs<'js> for JsJwk {
  fn into_js(self, ctx: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
    let jwk = self.0;
    let object = Object::new(ctx.clone())?;
    let text = |key: &str, value: Option<&str>| match value {
      Some(value) => define_field(&object, key, value),
      None => Ok(()),
    };
    text("alg", jwk.alg.as_deref())?;
    text("crv", jwk.crv.as_deref())?;
    text("d", jwk.d.as_ref().map(|d| d.as_str()))?;
    if let Some(ext) = jwk.ext {
      define_field(&object, "ext", ext)?;
    }
    text("k", jwk.k.as_ref().map(|k| k.as_str()))?;
    if let Some(ops) = &jwk.key_ops {
      define_field(&object, "key_ops", array_of(ctx, ops.iter().map(String::as_str))?)?;
    }
    text("kty", jwk.kty.as_deref())?;
    text("use", jwk.key_use.as_deref())?;
    text("x", jwk.x.as_deref())?;
    text("y", jwk.y.as_deref())?;
    Ok(object.into_value())
  }
}

/// A shape crypto.js never hands over: an internal error.
fn malformed(ctx: &Ctx<'_>, what: &str) -> rquickjs::Error {
  Exception::throw_internal(ctx, &format!("crypto: {what} has no known shape"))
}

/// The normalized algorithm record crypto.js made, as forge's parameters.
fn params_of(ctx: &Ctx<'_>, record: JsNeutral) -> rquickjs::Result<AlgorithmParams> {
  let Neutral::Map(members) = record.0 else {
    return Err(malformed(ctx, "an algorithm"));
  };
  let mut params = AlgorithmParams::default();
  for (key, value) in members {
    match (key.as_str(), value) {
      (NAME, Neutral::String(name)) => params.name = name,
      (NAMED_CURVE, Neutral::String(curve)) => params.named_curve = Some(curve),
      (HASH, Neutral::String(hash)) => params.hash = Some(hash),
      (LENGTH, Neutral::Int(length)) => {
        params.length = Some(u32::try_from(length).map_err(|_| malformed(ctx, "an algorithm's length"))?)
      }
      _ => return Err(malformed(ctx, "an algorithm")),
    }
  }
  Ok(params)
}

/// A JsonWebKey record crypto.js converted, as forge's `Jwk`.
fn jwk_of(ctx: &Ctx<'_>, record: Neutral) -> rquickjs::Result<core::Jwk> {
  let Neutral::Map(members) = record else {
    return Err(malformed(ctx, "a JsonWebKey"));
  };
  let mut jwk = core::Jwk::default();
  for (key, value) in members {
    match (key.as_str(), value) {
      ("ext", Neutral::Bool(ext)) => jwk.ext = Some(ext),
      ("key_ops", Neutral::List(ops)) => {
        let ops = ops.into_iter().map(|op| match op {
          Neutral::String(op) => Ok(op),
          _ => Err(malformed(ctx, "a JsonWebKey's key_ops")),
        });
        jwk.key_ops = Some(ops.collect::<rquickjs::Result<_>>()?);
      }
      (member, Neutral::String(text)) => {
        let slot = match member {
          "alg" => &mut jwk.alg,
          "crv" => &mut jwk.crv,
          // The private members move into wiped strings, no copy.
          "d" => {
            jwk.d = Some(Zeroizing::new(text));
            continue;
          }
          "k" => {
            jwk.k = Some(Zeroizing::new(text));
            continue;
          }
          "kty" => &mut jwk.kty,
          "use" => &mut jwk.key_use,
          "x" => &mut jwk.x,
          "y" => &mut jwk.y,
          _ => return Err(malformed(ctx, "a JsonWebKey")),
        };
        *slot = Some(text);
      }
      _ => return Err(malformed(ctx, "a JsonWebKey")),
    }
  }
  Ok(jwk)
}

/// The usages crypto.js converted (KeyUsage values).
fn usages_of(ctx: &Ctx<'_>, api: &str, names: Vec<String>) -> rquickjs::Result<KeyUsages> {
  KeyUsages::parse(&names).map_err(|error| throw_crypto(ctx, api, error))
}

/// The bytes of a view crypto.js made (webidl.js `viewBytes`), read in
/// place; a detached buffer holds none.
fn view<'a>(array: &'a TypedArray<'_, u8>) -> &'a [u8] {
  bytes(array).unwrap_or(&[])
}

/// `lookup(op, name, api)`: the registration of the algorithm `name` for
/// the `SubtleCrypto` method `op`.
fn lookup(ctx: Ctx<'_>, op: String, name: String, api: String) -> rquickjs::Result<JsNeutral> {
  let op = Operation::parse(&op).ok_or_else(|| malformed(&ctx, "an operation"))?;
  core::lookup(op, &name)
    .map(|registration| JsNeutral(registration.into()))
    .map_err(|error| throw_crypto(&ctx, &api, error))
}

/// Fill `array` from the OS random source when it is one of the nine
/// integer typed arrays (its own range; a detached buffer holds no bytes);
/// `None` for any other view (a float array, a DataView).
fn integer_array_fill(array: &Value<'_>) -> Option<Result<(), CryptoError>> {
  macro_rules! fill_as {
    ($($element:ty),*) => {
      $(if let Ok(typed) = TypedArray::<$element>::from_value(array.clone()) {
        // SAFETY: `typed` is the only borrow of its bytes while the slice
        // lives, and fill_random runs no JS.
        return Some(unsafe { bytes_mut(&typed) }.map_or(Ok(()), core::fill_random));
      })*
    };
  }
  fill_as!(i8, u8, rquickjs::U8Clamped, i16, u16, i32, u32, i64, u64);
  None
}

/// `fillRandom(array)`: fill an ArrayBufferView crypto.js checked from the
/// OS random source; any other than the nine integer typed arrays is a
/// "TypeMismatchError", more than `MAX_RANDOM_BYTES` a "QuotaExceededError".
fn fill_random(ctx: Ctx<'_>, array: Value<'_>) -> rquickjs::Result<()> {
  let filled = integer_array_fill(&array)
    .unwrap_or_else(|| Err(CryptoError::TypeMismatch("the array is not an integer typed array".into())));
  filled.map_err(|error| throw_crypto(&ctx, GET_RANDOM_VALUES, error))
}

fn random_uuid(ctx: Ctx<'_>) -> rquickjs::Result<String> {
  core::random_uuid().map_err(|error| throw_crypto(&ctx, RANDOM_UUID, error))
}

fn digest(ctx: Ctx<'_>, algorithm: JsNeutral, data: TypedArray<'_, u8>) -> rquickjs::Result<CryptoBytes> {
  let params = params_of(&ctx, algorithm)?;
  core::digest(&params, view(&data)).map(CryptoBytes::Plain).map_err(|error| throw_crypto(&ctx, DIGEST, error))
}

/// `generateKey(...)`: the handles made, `[key]` or `[publicKey,
/// privateKey]`.
fn generate_key(
  ctx: Ctx<'_>,
  algorithm: JsNeutral,
  extractable: bool,
  usages: Vec<String>,
) -> rquickjs::Result<JsArray<KeyHandle>> {
  let params = params_of(&ctx, algorithm)?;
  let usages = usages_of(&ctx, GENERATE_KEY, usages)?;
  let generated =
    core::generate_key(&params, extractable, usages).map_err(|error| throw_crypto(&ctx, GENERATE_KEY, error))?;
  Ok(JsArray(match generated {
    core::Generated::Key(key) => vec![KeyHandle { key }],
    core::Generated::Pair { public, private } => vec![KeyHandle { key: public }, KeyHandle { key: private }],
  }))
}

/// `importKey(format, data, ...)`: `data` is a Uint8Array (raw, spki,
/// pkcs8) or a JsonWebKey record (jwk).
fn import_key<'js>(
  ctx: Ctx<'js>,
  format: String,
  data: Value<'js>,
  algorithm: JsNeutral,
  extractable: bool,
  usages: Vec<String>,
) -> rquickjs::Result<KeyHandle> {
  let format = KeyFormat::parse(&format).map_err(|error| throw_crypto(&ctx, IMPORT_KEY, error))?;
  let params = params_of(&ctx, algorithm)?;
  let usages = usages_of(&ctx, IMPORT_KEY, usages)?;
  let imported = match TypedArray::<u8>::from_value(data.clone()) {
    Ok(array) => core::import_key(format, KeyData::Bytes(view(&array)), &params, extractable, usages),
    Err(_) => {
      let JsNeutral(record) = rquickjs::FromJs::from_js(&ctx, data)?;
      core::import_key(format, KeyData::Jwk(&jwk_of(&ctx, record)?), &params, extractable, usages)
    }
  };
  imported.map(|key| KeyHandle { key }).map_err(|error| throw_crypto(&ctx, IMPORT_KEY, error))
}

/// `exportKey(format, handle)`: an ArrayBuffer, or a JsonWebKey object.
fn export_key<'js>(ctx: Ctx<'js>, format: String, key: Class<'js, KeyHandle>) -> rquickjs::Result<Value<'js>> {
  let format = KeyFormat::parse(&format).map_err(|error| throw_crypto(&ctx, EXPORT_KEY, error))?;
  let exported = core::export_key(format, &key.borrow().key).map_err(|error| throw_crypto(&ctx, EXPORT_KEY, error))?;
  match exported {
    core::Exported::Bytes(bytes) => CryptoBytes::Secret(bytes).into_js(&ctx),
    core::Exported::Jwk(jwk) => JsJwk(jwk).into_js(&ctx),
  }
}

fn sign<'js>(
  ctx: Ctx<'js>,
  algorithm: JsNeutral,
  key: Class<'js, KeyHandle>,
  data: TypedArray<'js, u8>,
) -> rquickjs::Result<CryptoBytes> {
  let params = params_of(&ctx, algorithm)?;
  core::sign(&params, &key.borrow().key, view(&data))
    .map(CryptoBytes::Plain)
    .map_err(|error| throw_crypto(&ctx, SIGN, error))
}

fn verify<'js>(
  ctx: Ctx<'js>,
  algorithm: JsNeutral,
  key: Class<'js, KeyHandle>,
  signature: TypedArray<'js, u8>,
  data: TypedArray<'js, u8>,
) -> rquickjs::Result<bool> {
  let params = params_of(&ctx, algorithm)?;
  core::verify(&params, &key.borrow().key, view(&signature), view(&data))
    .map_err(|error| throw_crypto(&ctx, VERIFY, error))
}

/// Install `crypto` and the `Crypto`, `SubtleCrypto` and `CryptoKey`
/// interfaces.
pub(crate) fn init_crypto<'js>(ctx: &Ctx<'js>) {
  let deps = Object::new(ctx.clone()).expect("crypto deps");
  let native = |name: &str, function: rquickjs::Result<Function<'js>>| {
    define_field(&deps, name, function.expect("a crypto native")).expect("crypto deps native");
  };
  native("lookup", Function::new(ctx.clone(), lookup));
  native("fillRandom", Function::new(ctx.clone(), fill_random));
  native("randomUUID", Function::new(ctx.clone(), random_uuid));
  native("digest", Function::new(ctx.clone(), digest));
  native("generateKey", Function::new(ctx.clone(), generate_key));
  native("importKey", Function::new(ctx.clone(), import_key));
  native("exportKey", Function::new(ctx.clone(), export_key));
  native("sign", Function::new(ctx.clone(), sign));
  native("verify", Function::new(ctx.clone(), verify));
  let usages = JsArray(KeyUsage::ALL.iter().map(|usage| usage.name()).collect());
  define_field(&deps, "keyUsages", usages).expect("crypto deps keyUsages");
  let formats = JsArray(KeyFormat::ALL.iter().map(|format| format.name()).collect());
  define_field(&deps, "keyFormats", formats).expect("crypto deps keyFormats");
  define_field(&deps, "DOMException", dom_exception_constructor(ctx).expect("the DOMException constructor"))
    .expect("crypto deps DOMException");
  define_field(&deps, "webidl", crate::standards_plugins::webidl::exports(ctx).expect("the webidl exports"))
    .expect("crypto deps webidl");
  let exports = js_source::build(ctx, &CryptoSource::SOURCE, (deps,)).catch(ctx).expect("build crypto.js");
  js_source::install_globals(ctx, &exports, GLOBALS).catch(ctx).expect("install the crypto globals");
  let crypto = js_source::export(ctx, &exports, "crypto").catch(ctx).expect("the crypto object");
  ctx.globals().set("crypto", crypto).expect("set the crypto global");
}
