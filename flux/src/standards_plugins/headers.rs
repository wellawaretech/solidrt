// The Fetch standard's `Headers`, with all of its members: a header list of
// (name, value) pairs in insertion order, names lower case, read case-
// insensitively; iteration and `forEach` over the standard's "sort and
// combine" view (names sorted, the values of a repeated name joined by ", ",
// each `set-cookie` its own entry); the `HeadersInit` union (a `Headers`, a
// sequence of pairs, a record); every name and value converted as Web IDL
// converts a ByteString and checked as the standard checks a header. Left
// out: the guards (a `Headers` is never immutable), which exist for the
// browsers' forbidden headers. The list and its rules are
// `forge::header::HeaderList`; this class converts and checks what JS hands
// it.

use std::cell::{Cell, RefCell};

use rquickjs::atom::PredefinedAtom;
use rquickjs::class::{Trace, Tracer};
use rquickjs::function::{Opt, This};
use rquickjs::object::Property;
use rquickjs::{Array, Class, Coerced, Ctx, Exception, Filter, Function, JsLifetime, Object, Value};

use crate::plugins::marshal::{define_element, iter_result, usv_string, Branded, Constructing, JsArray};
use forge::header::{checked_name, HeaderList};

#[derive(JsLifetime)]
#[rquickjs::class(rename = "Headers")]
pub struct Headers {
  /// The header list: lower-case names, values as the standard normalizes
  /// them, in insertion order.
  #[qjs(skip_trace)]
  list: RefCell<HeaderList>,
}

impl<'js> Trace<'js> for Headers {
  fn trace<'a>(&self, _tracer: Tracer<'a, 'js>) {}
}

/// A (name, value) pair checked and normalized, as `append`, `set` and
/// every init take it in.
fn checked_pair(name: &str, value: &str) -> Result<(String, String), String> {
  Ok((checked_name(name)?, forge::header::checked_value(value)?))
}

/// `value` converted as Web IDL converts a ByteString argument: ToString,
/// a lone surrogate as U+FFFD, which the name or value check then refuses
/// with the header `TypeError` (a code unit above U+00FF).
fn byte_string<'js>(ctx: &Ctx<'js>, value: Value<'js>) -> rquickjs::Result<String> {
  usv_string(ctx, value)
}

fn type_error(ctx: &Ctx<'_>, api: &str, message: &str) -> rquickjs::Error {
  Exception::throw_type(ctx, &format!("{api}: {message}"))
}

/// Which part of each pair an iterator yields.
#[derive(Clone, Copy)]
enum IterKind {
  Entries,
  Keys,
  Values,
}

impl Headers {
  /// A `Headers` over a list already checked (`header_pairs_from_init`).
  pub(crate) fn from_pairs(list: Vec<(String, String)>) -> Headers {
    Headers { list: RefCell::new(HeaderList::from_checked(list)) }
  }

  /// The header list, for Rust-side use (a reply's headers, a request's).
  pub(crate) fn pairs(&self) -> Vec<(String, String)> {
    self.list.borrow().pairs().to_vec()
  }

  /// Whether the list holds `name` (lower case).
  pub(crate) fn contains(&self, name: &str) -> bool {
    self.list.borrow().contains(name)
  }

  /// The values of `name` (lower case) joined by ", ", as `get` gives them;
  /// `None` when the list has none.
  pub(crate) fn combined(&self, name: &str) -> Option<String> {
    self.list.borrow().get(name)
  }

  /// Append a checked pair (Rust side: a default `Content-Type`).
  pub(crate) fn push(&self, name: &str, value: &str) {
    self.list.borrow_mut().append(name.to_string(), value.to_string());
  }

  /// The standard's "sort and combine".
  pub(crate) fn sorted_combined(&self) -> Vec<(String, String)> {
    self.list.borrow().sort_and_combine()
  }

  fn iterator<'js>(this: Class<'js, Headers>, kind: IterKind) -> rquickjs::Result<Class<'js, HeadersIterator<'js>>> {
    let ctx = this.ctx().clone();
    Class::instance(ctx, HeadersIterator { headers: this, kind, index: Cell::new(0) })
  }
}

#[rquickjs::methods]
impl Headers {
  #[qjs(constructor)]
  pub fn new<'js>(ctx: Ctx<'js>, _new: Constructing<Headers>, init: Opt<Value<'js>>) -> rquickjs::Result<Self> {
    let list = match init.0 {
      Some(init) => header_pairs_from_init(&ctx, &init, "Headers")?,
      None => Vec::new(),
    };
    Ok(Headers::from_pairs(list))
  }

  pub fn append<'js>(
    this: Branded<'js, Self>,
    ctx: Ctx<'js>,
    name: Value<'js>,
    value: Value<'js>,
  ) -> rquickjs::Result<()> {
    let this = this.borrow();
    let (name, value) = (byte_string(&ctx, name)?, byte_string(&ctx, value)?);
    let (name, value) = checked_pair(&name, &value).map_err(|e| type_error(&ctx, "Headers.append", &e))?;
    this.list.borrow_mut().append(name, value);
    Ok(())
  }

  pub fn delete<'js>(this: Branded<'js, Self>, ctx: Ctx<'js>, name: Value<'js>) -> rquickjs::Result<()> {
    let this = this.borrow();
    let name = checked_name(&byte_string(&ctx, name)?).map_err(|e| type_error(&ctx, "Headers.delete", &e))?;
    this.list.borrow_mut().delete(&name);
    Ok(())
  }

  /// The values of `name` joined by ", ", in list order; `null` when the
  /// list has none.
  pub fn get<'js>(this: Branded<'js, Self>, ctx: Ctx<'js>, name: Value<'js>) -> rquickjs::Result<Value<'js>> {
    let this = this.borrow();
    let name = checked_name(&byte_string(&ctx, name)?).map_err(|e| type_error(&ctx, "Headers.get", &e))?;
    let joined = this.combined(&name);
    match joined {
      Some(value) => Ok(rquickjs::String::from_str(ctx, &value)?.into_value()),
      None => Ok(Value::new_null(ctx)),
    }
  }

  /// Every `set-cookie` value, in list order.
  #[qjs(rename = "getSetCookie")]
  pub fn get_set_cookie<'js>(this: Branded<'js, Self>) -> JsArray<String> {
    let this = this.borrow();
    let cookies = this.list.borrow().get_set_cookie();
    JsArray(cookies)
  }

  pub fn has<'js>(this: Branded<'js, Self>, ctx: Ctx<'js>, name: Value<'js>) -> rquickjs::Result<bool> {
    let this = this.borrow();
    let name = checked_name(&byte_string(&ctx, name)?).map_err(|e| type_error(&ctx, "Headers.has", &e))?;
    Ok(this.contains(&name))
  }

  /// Replace the first value of `name` in place and drop the others, or
  /// append it.
  pub fn set<'js>(
    this: Branded<'js, Self>,
    ctx: Ctx<'js>,
    name: Value<'js>,
    value: Value<'js>,
  ) -> rquickjs::Result<()> {
    let this = this.borrow();
    let (name, value) = (byte_string(&ctx, name)?, byte_string(&ctx, value)?);
    let (name, value) = checked_pair(&name, &value).map_err(|e| type_error(&ctx, "Headers.set", &e))?;
    this.list.borrow_mut().set(name, value);
    Ok(())
  }

  /// `callback(value, name, headers)` for each pair of the sorted and
  /// combined view, read anew before each call: a change the callback makes
  /// shows from the next pair on.
  #[qjs(rename = "forEach")]
  pub fn for_each<'js>(
    this: Branded<'js, Headers>,
    callback: Function<'js>,
    this_arg: Opt<Value<'js>>,
  ) -> rquickjs::Result<()> {
    let receiver = this_arg.0.unwrap_or_else(|| Value::new_undefined(callback.ctx().clone()));
    let mut i = 0;
    loop {
      let pair = this.0.borrow().sorted_combined().into_iter().nth(i);
      let Some((name, value)) = pair else { return Ok(()) };
      callback.call::<_, ()>((This(receiver.clone()), value, name, this.0.clone()))?;
      i += 1;
    }
  }

  #[qjs(rename = "entries")]
  pub fn js_entries<'js>(this: Branded<'js, Headers>) -> rquickjs::Result<Class<'js, HeadersIterator<'js>>> {
    Headers::iterator(this.0, IterKind::Entries)
  }

  pub fn keys<'js>(this: Branded<'js, Headers>) -> rquickjs::Result<Class<'js, HeadersIterator<'js>>> {
    Headers::iterator(this.0, IterKind::Keys)
  }

  pub fn values<'js>(this: Branded<'js, Headers>) -> rquickjs::Result<Class<'js, HeadersIterator<'js>>> {
    Headers::iterator(this.0, IterKind::Values)
  }
}

/// The iterator of `entries`, `keys`, `values` and `[Symbol.iterator]`, as
/// Web IDL's pair iterator behaves: each `next()` reads the sorted and
/// combined view anew at its index, so a change while iterating shows. Its
/// class name is Web IDL's "<tag> Iterator", what a failed brand check
/// names.
#[derive(JsLifetime)]
#[rquickjs::class(rename = "Headers Iterator")]
pub struct HeadersIterator<'js> {
  headers: Class<'js, Headers>,
  #[qjs(skip_trace)]
  kind: IterKind,
  #[qjs(skip_trace)]
  index: Cell<usize>,
}

impl<'js> Trace<'js> for HeadersIterator<'js> {
  fn trace<'a>(&self, tracer: Tracer<'a, 'js>) {
    self.headers.trace(tracer);
  }
}

#[rquickjs::methods]
impl<'js> HeadersIterator<'js> {
  pub fn next(this: Branded<'js, Self>, ctx: Ctx<'js>) -> rquickjs::Result<Object<'js>> {
    let this = this.borrow();
    let index = this.index.get();
    let pair = this.headers.borrow().sorted_combined().into_iter().nth(index);
    let Some((name, value)) = pair else {
      return iter_result(&ctx, None);
    };
    this.index.set(index + 1);
    let item = match this.kind {
      IterKind::Keys => rquickjs::String::from_str(ctx.clone(), &name)?.into_value(),
      IterKind::Values => rquickjs::String::from_str(ctx.clone(), &value)?.into_value(),
      IterKind::Entries => {
        let entry = Array::new(ctx.clone())?;
        define_element(&entry, 0, name)?;
        define_element(&entry, 1, value)?;
        entry.into_value()
      }
    };
    iter_result(&ctx, Some(item))
  }
}

/// The pairs of a `HeadersInit` value, checked and normalized: a `Headers`
/// (its list copied), a sequence of two-item sequences (any iterable, read
/// through `Symbol.iterator`), or a record (own enumerable string keys).
/// `undefined` is no headers; anything else (`null` and every primitive) is
/// a `TypeError`, as Web IDL's union conversion makes it. `api` names the
/// caller in the error.
pub(crate) fn header_pairs_from_init<'js>(
  ctx: &Ctx<'js>,
  init: &Value<'js>,
  api: &str,
) -> rquickjs::Result<Vec<(String, String)>> {
  if init.is_undefined() {
    return Ok(Vec::new());
  }
  if let Ok(other) = Class::<Headers>::from_value(init) {
    return Ok(other.borrow().pairs());
  }
  let Some(object) = init.as_object() else {
    return Err(type_error(ctx, api, "headers must be a Headers, a sequence of pairs or a record"));
  };
  let iterator: Value<'js> = object.get(PredefinedAtom::SymbolIterator)?;
  let mut pairs = Vec::new();
  if !iterator.is_undefined() && !iterator.is_null() {
    let Some(iterator) = iterator.into_function() else {
      return Err(type_error(ctx, api, "the headers' Symbol.iterator is no function"));
    };
    for item in iterate(object, &iterator)? {
      let Some(pair) = item.as_object() else {
        return Err(type_error(ctx, api, "a header pair must be a sequence of a name and a value"));
      };
      let method: Value<'js> = pair.get(PredefinedAtom::SymbolIterator)?;
      let Some(method) = method.into_function() else {
        return Err(type_error(ctx, api, "a header pair must be a sequence of a name and a value"));
      };
      let [name, value]: [Value<'js>; 2] = iterate(pair, &method)?.try_into().map_err(|items: Vec<Value<'js>>| {
        type_error(ctx, api, &format!("a header pair has 2 items, not {}", items.len()))
      })?;
      let (name, value) = (byte_string(ctx, name)?, byte_string(ctx, value)?);
      pairs.push(checked_pair(&name, &value).map_err(|e| type_error(ctx, api, &e))?);
    }
    return Ok(pairs);
  }
  // A record: every own enumerable key, a symbol among them a TypeError
  // (a symbol has no ByteString form).
  for key in object.own_keys::<Value<'js>>(Filter::new().string().symbol().enum_only()) {
    let key = key?;
    if key.is_symbol() {
      return Err(type_error(ctx, api, "a header record's key must be a string, not a symbol"));
    }
    let name = byte_string(ctx, key.clone())?;
    let value = byte_string(ctx, object.get::<_, Value>(key)?)?;
    pairs.push(checked_pair(&name, &value).map_err(|e| type_error(ctx, api, &e))?);
  }
  Ok(pairs)
}

/// The items of `iterable` through its iterator `method`, to the end.
fn iterate<'js>(iterable: &Object<'js>, method: &Function<'js>) -> rquickjs::Result<Vec<Value<'js>>> {
  let iterator: Object<'js> = method.call((This(iterable.clone()),))?;
  let next: Function<'js> = iterator.get("next")?;
  let mut items = Vec::new();
  loop {
    let step: Object<'js> = next.call((This(iterator.clone()),))?;
    let done: Coerced<bool> = step.get("done")?;
    if done.0 {
      return Ok(items);
    }
    items.push(step.get("value")?);
  }
}

/// A `Headers` over pairs from the wire (Rust side): names lower-cased.
#[cfg(feature = "http")]
pub(crate) fn headers_from_pairs<'js>(
  ctx: &Ctx<'js>,
  pairs: Vec<(String, String)>,
) -> rquickjs::Result<Class<'js, Headers>> {
  Class::instance(ctx.clone(), Headers { list: RefCell::new(HeaderList::from_wire(pairs)) })
}

/// A `Headers` holding a copy of `other`'s list.
pub(crate) fn headers_copy<'js>(ctx: &Ctx<'js>, other: &Headers) -> rquickjs::Result<Class<'js, Headers>> {
  Class::instance(ctx.clone(), Headers { list: RefCell::new(other.list.borrow().clone()) })
}

pub(crate) fn init_headers(ctx: &Ctx<'_>) {
  crate::plugins::js_source::define_class::<Headers>(ctx).expect("define Headers class");
  crate::plugins::marshal::to_string_tag::<Headers>(ctx, "Headers");
  let prototype = Class::<Headers>::prototype(ctx).ok().flatten().expect("the Headers prototype");
  crate::standards_plugins::inspect::define_entries::<Headers>(ctx, &prototype).expect("Headers inspect method");
  // The iterator's prototype chains to %IteratorPrototype% (its
  // `Symbol.iterator` returns itself) and carries Web IDL's tag.
  let iterator_prototype = Class::<HeadersIterator>::prototype(ctx).ok().flatten().expect("HeadersIterator prototype");
  let intrinsic = crate::standards_plugins::webidl::iterator_prototype(ctx).expect("%IteratorPrototype%");
  iterator_prototype.set_prototype(Some(&intrinsic)).expect("chain the Headers iterator");
  crate::plugins::marshal::to_string_tag::<HeadersIterator>(ctx, "Headers Iterator");
  crate::plugins::js_source::name_members(ctx, &iterator_prototype).expect("name the Headers iterator's members");
  // Web IDL's pair iterable: `[Symbol.iterator]` is `entries` itself.
  let entries: Value = prototype.get("entries").expect("Headers.prototype.entries");
  prototype
    .prop(PredefinedAtom::SymbolIterator, Property::from(entries).writable().configurable())
    .expect("Headers.prototype[Symbol.iterator]");
}
