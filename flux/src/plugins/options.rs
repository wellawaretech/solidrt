// Reading an options object: each option by its name, with its type checked.
// Every error is a `TypeError` that names the call and the option, and never
// shows the value.

use std::time::Duration;

use rquickjs::{Ctx, Exception, Object, Value};

#[cfg(feature = "ssh")]
use crate::plugins::marshal::array_length;
use crate::plugins::marshal::{limit, present_field, whole_number, OptArg};

/// An options object as one call reads it.
pub(crate) struct Fields<'js> {
  object: Object<'js>,
  api: &'static str,
  /// What stands before the name of an option in an error: "pty.".
  within: &'static str,
}

impl<'js> Fields<'js> {
  /// The options of `api`, which are an object, or absent.
  pub(crate) fn of(ctx: &Ctx<'js>, api: &'static str, options: OptArg<Value<'js>>) -> rquickjs::Result<Fields<'js>> {
    let object = match options.0 {
      None => Object::new(ctx.clone())?,
      Some(value) if value.is_undefined() || value.is_null() => Object::new(ctx.clone())?,
      Some(value) => match value.into_object() {
        Some(object) => object,
        None => return Err(Exception::throw_type(ctx, &format!("{api}: the options must be an object"))),
      },
    };
    Ok(Fields { object, api, within: "" })
  }

  /// Another object among these options. `within` stands before the names of
  /// its own ones in an error.
  pub(crate) fn nested(&self, object: Object<'js>, within: &'static str) -> Fields<'js> {
    Fields { object, api: self.api, within }
  }

  pub(crate) fn error(&self, message: impl std::fmt::Display) -> rquickjs::Error {
    Exception::throw_type(self.object.ctx(), &format!("{}: {message}", self.api))
  }

  pub(crate) fn must_be(&self, name: &str, what: &str) -> rquickjs::Error {
    self.error(format!("{}{name} must be {what}", self.within))
  }

  /// The names of what is there.
  pub(crate) fn names(&self) -> rquickjs::Result<Vec<String>> {
    self.object.keys::<String>().collect()
  }

  /// `None` for an option that is absent, `undefined` or `null`.
  pub(crate) fn value(&self, name: &str) -> rquickjs::Result<Option<Value<'js>>> {
    present_field(&self.object, name)
  }

  pub(crate) fn read<T>(
    &self,
    name: &str,
    what: &str,
    read: impl FnOnce(&Value<'js>) -> Option<T>,
  ) -> rquickjs::Result<Option<T>> {
    match self.value(name)? {
      None => Ok(None),
      Some(value) => read(&value).map(Some).ok_or_else(|| self.must_be(name, what)),
    }
  }

  pub(crate) fn text(&self, name: &str) -> rquickjs::Result<Option<String>> {
    self.read(name, "a string", text)
  }

  pub(crate) fn required_text(&self, name: &str) -> rquickjs::Result<String> {
    self.text(name)?.ok_or_else(|| self.must_be(name, "a string"))
  }

  #[cfg(feature = "ssh")]
  pub(crate) fn texts(&self, name: &str) -> rquickjs::Result<Option<Vec<String>>> {
    match self.value(name)? {
      None => Ok(None),
      Some(value) => match texts(&value)? {
        Some(texts) => Ok(Some(texts)),
        None => Err(self.must_be(name, "an array of strings")),
      },
    }
  }

  pub(crate) fn whole<T: TryFrom<i64>>(&self, name: &str, what: &str) -> rquickjs::Result<Option<T>> {
    self.read(name, what, whole)
  }

  /// A bound: a positive integer, or `Infinity`, which is `T`'s largest.
  pub(crate) fn bound(&self, name: &str) -> rquickjs::Result<Option<u64>> {
    let Some(value) = self.value(name)? else { return Ok(None) };
    let bound = limit(&value, u64::MAX, self.api, &format!("{}{name}", self.within));
    match bound {
      Ok(bound) => Ok(Some(bound.unwrap_or(u64::MAX))),
      Err(message) => Err(Exception::throw_type(self.object.ctx(), &message)),
    }
  }

  pub(crate) fn size(&self, name: &str) -> rquickjs::Result<Option<usize>> {
    Ok(self.bound(name)?.map(|bound| usize::try_from(bound).unwrap_or(usize::MAX)))
  }

  /// A time in milliseconds; `Infinity` is a time that no wait reaches.
  pub(crate) fn time(&self, name: &str) -> rquickjs::Result<Option<Duration>> {
    Ok(self.bound(name)?.map(Duration::from_millis))
  }

  /// The options object under `name`.
  pub(crate) fn within(&self, name: &str, within: &'static str) -> rquickjs::Result<Option<Fields<'js>>> {
    let object = self.read(name, "an object", |value| value.as_object().cloned())?;
    Ok(object.map(|object| self.nested(object, within)))
  }
}

/// A lone surrogate makes a string none: it has no UTF-8.
pub(crate) fn text(value: &Value<'_>) -> Option<String> {
  value.as_string()?.to_string().ok()
}

pub(crate) fn whole<T: TryFrom<i64>>(value: &Value<'_>) -> Option<T> {
  T::try_from(whole_number(value.as_number()?)?).ok()
}

/// `None` when `value` is no array of strings.
#[cfg(feature = "ssh")]
pub(crate) fn texts(value: &Value<'_>) -> rquickjs::Result<Option<Vec<String>>> {
  let Some(array) = value.as_array() else { return Ok(None) };
  let mut texts = Vec::new();
  for index in 0..array_length(array)? {
    match text(&array.get::<Value>(index)?) {
      Some(text) => texts.push(text),
      None => return Ok(None),
    }
  }
  Ok(Some(texts))
}

/// One value, or the values of an array.
#[cfg(feature = "ssh")]
pub(crate) fn one_or_more<'js>(value: Value<'js>) -> rquickjs::Result<Vec<Value<'js>>> {
  let Some(array) = value.as_array() else { return Ok(vec![value]) };
  let mut values = Vec::new();
  for index in 0..array_length(array)? {
    values.push(array.get(index)?);
  }
  Ok(values)
}
