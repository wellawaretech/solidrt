// The WHATWG URL Standard's `URL` and `URLSearchParams` globals. The classes
// are plain JS (url.js: the live link between the two objects, the init
// forms, the Web IDL conversions and the iterators), a per-engine source
// (plugins/js_source.rs) built here over natives that forward to forge::url:
// the parser over the url crate, and the list of a `URLSearchParams`
// (`SearchParamsHandle` over `forge::url::SearchParams`, no global). The
// source's internals (`paramsText`, the serialized form of a
// `URLSearchParams`, by its private brand) stay in context userdata for the
// Fetch body.

use std::cell::RefCell;

use rquickjs::{CatchResultExt, Ctx, Exception, Function, JsLifetime, Object, Value};

use crate::plugins::js_source::{self, include_source, JsSource, SourceTag};
use crate::plugins::marshal::{array_of, define_field, JsArray, OptArg};
use crate::plugins::value::Neutral;

/// The tag of url.js's exports; stack frames inside the implementation cite
/// `flux:url`. Its internals: `paramsText(value)`.
struct UrlSource;

impl SourceTag for UrlSource {
  const SOURCE: JsSource = include_source!("url");
}

const GLOBALS: &[&str] = &["URL", "URLSearchParams"];

/// A record as JS reads it: an object of `href` and the ten components, or
/// `null` where forge::url has none.
fn record_or_null(record: Option<forge::url::UrlRecord>) -> Neutral {
  Neutral(record.map_or(forge::Value::Null, forge::Value::from))
}

/// The list a `URLSearchParams` holds. Its strings come from url.js after
/// their USVString conversion.
#[derive(rquickjs::class::Trace, JsLifetime)]
#[rquickjs::class(rename = "SearchParamsHandle")]
pub(crate) struct SearchParamsHandle {
  #[qjs(skip_trace)]
  params: RefCell<forge::url::SearchParams>,
}

impl SearchParamsHandle {
  fn of(params: forge::url::SearchParams) -> SearchParamsHandle {
    SearchParamsHandle { params: RefCell::new(params) }
  }
}

#[rquickjs::methods]
impl SearchParamsHandle {
  #[qjs(get)]
  pub fn size(&self) -> usize {
    self.params.borrow().len()
  }

  /// The pair at `index` as `[name, value]`, or `undefined` past the end.
  pub fn at(&self, index: usize) -> Option<JsArray<String>> {
    self.params.borrow().entry(index).map(|(name, value)| JsArray(vec![name.clone(), value.clone()]))
  }

  /// Every pair, flat: `[name, value, name, value, ...]`, what an
  /// iteration's snapshot is.
  pub fn flat<'js>(&self, ctx: Ctx<'js>) -> rquickjs::Result<rquickjs::Array<'js>> {
    let params = self.params.borrow();
    array_of(&ctx, params.pairs().iter().flat_map(|(name, value)| [name.as_str(), value.as_str()]))
  }

  /// Every pair as `[name, value]`.
  pub fn entries(&self) -> JsArray<JsArray<String>> {
    JsArray(
      self.params.borrow().pairs().iter().map(|(name, value)| JsArray(vec![name.clone(), value.clone()])).collect(),
    )
  }

  pub fn append(&self, name: String, value: String) {
    self.params.borrow_mut().append(name, value);
  }

  pub fn delete(&self, name: String, value: OptArg<String>) {
    self.params.borrow_mut().delete(&name, value.0.as_deref());
  }

  /// The first value of `name`, or `null`.
  pub fn get<'js>(&self, ctx: Ctx<'js>, name: String) -> rquickjs::Result<Value<'js>> {
    match self.params.borrow().get(&name) {
      Some(value) => Ok(rquickjs::String::from_str(ctx, value)?.into_value()),
      None => Ok(Value::new_null(ctx)),
    }
  }

  #[qjs(rename = "getAll")]
  pub fn get_all(&self, name: String) -> JsArray<String> {
    JsArray(self.params.borrow().get_all(&name))
  }

  pub fn has(&self, name: String, value: OptArg<String>) -> bool {
    self.params.borrow().has(&name, value.0.as_deref())
  }

  pub fn set(&self, name: String, value: String) {
    self.params.borrow_mut().set(name, value);
  }

  pub fn sort(&self) {
    self.params.borrow_mut().sort();
  }

  pub fn serialize(&self) -> String {
    self.params.borrow().serialize()
  }

  /// The list becomes that of the URL's query `search`.
  #[qjs(rename = "replaceWithQuery")]
  pub fn replace_with_query(&self, search: String) {
    self.params.borrow_mut().replace_with_query(&search);
  }
}

/// The native side `url.js` is built over.
fn natives<'js>(ctx: &Ctx<'js>) -> rquickjs::Result<Object<'js>> {
  let natives = Object::new(ctx.clone())?;
  define_field(
    &natives,
    "parse",
    Function::new(ctx.clone(), |input: String, base: OptArg<String>| {
      record_or_null(forge::url::parse(&input, base.0.as_deref()))
    })?,
  )?;
  define_field(
    &natives,
    "canParse",
    Function::new(ctx.clone(), |input: String, base: OptArg<String>| forge::url::can_parse(&input, base.0.as_deref()))?,
  )?;
  define_field(
    &natives,
    "set",
    Function::new(
      ctx.clone(),
      |ctx: Ctx<'_>, href: String, name: String, value: String| -> rquickjs::Result<Neutral> {
        let Some(component) = forge::url::Component::from_name(&name) else {
          return Err(Exception::throw_type(&ctx, &format!("URL: no setter named {name}")));
        };
        Ok(record_or_null(forge::url::set(&href, component, &value)))
      },
    )?,
  )?;
  define_field(
    &natives,
    "newParams",
    Function::new(ctx.clone(), |query: String| SearchParamsHandle::of(forge::url::SearchParams::from_query(&query)))?,
  )?;
  define_field(
    &natives,
    "paramsOf",
    Function::new(ctx.clone(), |flat: Vec<String>| {
      let pairs = flat.as_chunks::<2>().0.iter().map(|[name, value]| (name.clone(), value.clone())).collect();
      SearchParamsHandle::of(forge::url::SearchParams::from_pairs(pairs))
    })?,
  )?;
  Ok(natives)
}

pub(crate) fn init_url(ctx: &Ctx<'_>) {
  let deps = Object::new(ctx.clone()).expect("url deps");
  define_field(&deps, "native", natives(ctx).expect("url natives")).expect("url deps native");
  define_field(&deps, "webidl", crate::standards_plugins::webidl::exports(ctx).expect("the webidl exports"))
    .expect("url deps");
  let exports = js_source::build(ctx, &UrlSource::SOURCE, (deps,)).catch(ctx).expect("build url.js");
  js_source::install_globals(ctx, &exports, GLOBALS).catch(ctx).expect("install the url globals");
  js_source::store_internals::<UrlSource>(ctx, &exports).catch(ctx).expect("store the url internals");
}

/// The serialized form of `val` when it is a `URLSearchParams` (by its
/// private brand, so a look-alike object is not one), else `None`. What a
/// `URLSearchParams` body is sent as.
pub(crate) fn search_params_text<'js>(ctx: &Ctx<'js>, val: &Value<'js>) -> rquickjs::Result<Option<String>> {
  js_source::call::<UrlSource, _>(ctx, "paramsText", (val.clone(),))
}
