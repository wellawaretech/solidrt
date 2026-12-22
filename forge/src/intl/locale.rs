//! Locale tags: ECMA-402's structural check and canonical form
//! (`canonicalize`), the check of a Unicode extension `type` option
//! (`check_type`), and the lookup of a requested list against the
//! available locales (`supported_locales`, `resolve`).

use icu_locale::LocaleCanonicalizer;
use icu_locale_core::extensions::unicode::Key;
use icu_locale_core::Locale;

use super::provider::Provider;
use super::{data_error, IntlError, AVAILABLE_LOCALES, DEFAULT_LOCALE};

/// The `-u-` singleton: a Unicode locale extension.
const UNICODE_SINGLETON: &str = "u";
/// The shortest and longest subtag of a Unicode extension `type` value.
const TYPE_SUBTAG_MIN: usize = 3;
const TYPE_SUBTAG_MAX: usize = 8;

fn invalid_tag(tag: &str) -> IntlError {
  IntlError::range(format!("Incorrect locale information provided: {tag}"))
}

/// The tag parsed, if it is a structurally valid BCP 47 language tag in
/// the sense of ECMA-402 (a Unicode BCP 47 locale identifier: no `_`
/// separator, no duplicate variant or singleton, no irregular tag).
fn parse(tag: &str) -> Result<Locale, IntlError> {
  if tag.contains('_') || !tag.is_ascii() {
    return Err(invalid_tag(tag));
  }
  Locale::try_from_str(tag).map_err(|_| invalid_tag(tag))
}

fn canonicalizer() -> Result<LocaleCanonicalizer, IntlError> {
  LocaleCanonicalizer::try_new_extended_unstable(&Provider).map_err(|e| data_error("locale alias", e))
}

/// `locale` in canonical form: aliases replaced, the case and the order of
/// the subtags and extensions canonical, a `true` keyword value dropped.
fn canonical(mut locale: Locale) -> Result<Locale, IntlError> {
  canonicalizer()?.canonicalize(&mut locale);
  Ok(locale)
}

/// ECMA-402's IsStructurallyValidLanguageTag and
/// CanonicalizeUnicodeLocaleId: the canonical form of `tag`, or a range
/// error for a tag that is not structurally valid.
pub fn canonicalize(tag: &str) -> Result<String, IntlError> {
  Ok(canonical(parse(tag)?)?.to_string())
}

/// Whether `value` is a Unicode extension `type` value.
fn is_type(value: &str) -> bool {
  value.split('-').all(|part| {
    (TYPE_SUBTAG_MIN..=TYPE_SUBTAG_MAX).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_alphanumeric())
  })
}

/// A range error unless `value` is a Unicode extension `type` value (the
/// `calendar` and `numberingSystem` options); `option` names the option in
/// the message.
pub fn check_type(option: &str, value: &str) -> Result<(), IntlError> {
  if value.is_ascii() && is_type(value) {
    Ok(())
  } else {
    Err(IntlError::range(format!("Invalid {option} (type subtag): {value}")))
  }
}

fn keyword(locale: &Locale, key: &str) -> Option<String> {
  let key = Key::try_from_str(key).ok()?;
  locale.extensions.unicode.keywords.get(&key).map(|value| value.to_string())
}

/// `locale` without its Unicode extension (`-u-...`), and that extension
/// (`-u-hc-h23`), if it has one.
fn split_unicode_extension(locale: &Locale) -> (String, Option<String>) {
  if locale.extensions.unicode.is_empty() {
    return (locale.to_string(), None);
  }
  let mut stripped = locale.clone();
  stripped.extensions.unicode.clear();
  (stripped.to_string(), Some(format!("-{UNICODE_SINGLETON}-{}", locale.extensions.unicode)))
}

/// ECMA-402's BestAvailableLocale: the longest prefix of `tag` (cut at a
/// subtag, never leaving a singleton last) that is available.
fn best_available(tag: &str) -> Option<&'static str> {
  let mut candidate = tag;
  loop {
    if let Some(found) = AVAILABLE_LOCALES.iter().find(|available| available.eq_ignore_ascii_case(candidate)) {
      return Some(found);
    }
    let mut cut = candidate.rfind('-')?;
    if cut >= 2 && candidate.as_bytes()[cut - 2] == b'-' {
      cut -= 2;
    }
    candidate = &candidate[..cut];
  }
}

/// ECMA-402's LookupSupportedLocales: the requested tags (canonical, as
/// CanonicalizeLocaleList gives them) that have an available match, in
/// order.
pub fn supported_locales(requested: &[String]) -> Vec<String> {
  requested
    .iter()
    .filter(|tag| parse(tag).ok().is_some_and(|locale| best_available(&split_unicode_extension(&locale).0).is_some()))
    .cloned()
    .collect()
}

/// The value of an option that may override a keyword of the requested
/// locale in `resolve`: undefined, `null` (DateTimeFormat's `hourCycle`
/// when `hour12` is given), or a string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyOption {
  Undefined,
  Null,
  Value(String),
}

/// The values the data supports for a relevant extension key, the default
/// first; `None` is the `null` a key may resolve to.
fn key_values(key: &str) -> &'static [Option<&'static str>] {
  match key {
    "ca" => &[Some("gregory")],
    "nu" => &[Some("latn")],
    // h24 is left out: ICU4X formats h11, h12 and h23 only.
    "hc" => &[None, Some("h11"), Some("h12"), Some("h23")],
    _ => &[],
  }
}

/// What ResolveLocale gives: the resolved locale (the available match with
/// the keywords it took from the request) and, per relevant key in the
/// order asked, the resolved value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolution {
  pub locale: String,
  pub values: Vec<Option<String>>,
}

/// ECMA-402's ResolveLocale with the lookup matcher (the best fit matcher
/// is the lookup one here): the first requested tag with an available
/// match, else the default locale; then each relevant key (`ca`, `hc`,
/// `nu`) takes the requested keyword where the data supports it, and the
/// option where the option is supported and differs, which drops the
/// keyword from the resolved locale.
pub fn resolve(requested: &[String], keys: &[(&str, KeyOption)]) -> Resolution {
  let mut found = DEFAULT_LOCALE.to_string();
  let mut requested_keywords = None;
  for tag in requested {
    let Ok(locale) = parse(tag) else { continue };
    let (without, extension) = split_unicode_extension(&locale);
    if let Some(available) = best_available(&without) {
      found = available.to_string();
      if extension.is_some() {
        requested_keywords = Some(locale);
      }
      break;
    }
  }
  let mut supported: Vec<(&str, String)> = Vec::new();
  let mut values = Vec::new();
  for (key, option) in keys {
    let data = key_values(key);
    let mut value: Option<&str> = data.first().copied().flatten();
    let mut keyword_taken: Option<String> = None;
    if let Some(requested) = requested_keywords.as_ref().and_then(|locale| keyword(locale, key)) {
      if let Some(entry) = data.iter().flatten().find(|v| **v == requested) {
        value = Some(entry);
        keyword_taken = Some(requested);
      }
    }
    let option_value = match option {
      KeyOption::Undefined => None,
      KeyOption::Null => Some(None),
      KeyOption::Value(text) => Some(Some(text.to_ascii_lowercase())),
    };
    if let Some(option_value) = option_value {
      let option_value = option_value.as_deref();
      if option_value != value {
        if let Some(entry) = data.iter().find(|v| **v == option_value) {
          value = *entry;
          keyword_taken = None;
        }
      }
    }
    if let Some(taken) = keyword_taken {
      supported.push((key, taken));
    }
    values.push(value.map(str::to_string));
  }
  if !supported.is_empty() {
    let mut keywords: Vec<String> = supported.iter().map(|(key, value)| format!("{key}-{value}")).collect();
    keywords.sort();
    found = format!("{found}-{UNICODE_SINGLETON}-{}", keywords.join("-"));
  }
  Resolution { locale: found, values }
}
