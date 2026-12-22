//! The en-US part of ECMA-402 that flux's `Intl` holds, engine-free:
//! locale tags and their resolution (`locale`), the zone rules (`zone`),
//! and dates and times (`datetime`, `Intl.DateTimeFormat`). The formatter
//! is a struct made from a plain options struct, with `format` and
//! `format_to_parts`; the host reads the option bag in the order ECMA-402
//! gives and hands the read values here.
//!
//! The formatters are ICU4X's stable components over forge's baked data
//! (`provider`, the one module that names it): `en-US`, with `en` available on
//! the same data. A request for any other locale resolves to the default,
//! by the standard's lookup. The zone rules are jiff's, on the platform's
//! tz database (the bundled one where the system has none); the system
//! zone is ore's fact (`ore::timezone`).
//!
//! What ECMA-402 accepts and this build does not carry (another calendar
//! than `gregory`, the `dayPeriod` option, the `h24` hour cycle) never
//! reaches these types: the host reads the option bag and reports a
//! left-out value (flux's intl sources throw a RangeError that names it).
//! The other constructors (`NumberFormat`, `PluralRules`, `Collator`, ...)
//! are left out; okf/horizon/intl.md records what a build of them taught.

pub mod datetime;
pub mod locale;
mod parts;
mod provider;
pub mod zone;

pub use parts::Part;

/// The default locale: what a request with no supported locale resolves
/// to.
pub const DEFAULT_LOCALE: &str = "en-US";

/// The locales the data carries, each on the same en-US data. ECMA-402's
/// lookup shortens a requested tag and never lengthens it, so `en` is
/// listed for a request of `en` (or of `en-GB`) to match.
pub const AVAILABLE_LOCALES: &[&str] = &["en", "en-US"];

/// The locale every formatter loads its data for.
fn data_locale() -> icu_locale_core::Locale {
  icu_locale_core::locale!("en-US")
}

/// An error a caller can reach with its input: ECMA-402 throws each as a
/// `RangeError`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IntlError {
  /// A value outside what the standard accepts (an invalid tag or `type`
  /// value, an unknown zone), or the baked data missing what a formatter
  /// loads (`data_error`); the text says which. The left-out option
  /// values are thrown by the host, which reads the option bag.
  Range(String),
}

impl std::fmt::Display for IntlError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      IntlError::Range(message) => f.write_str(message),
    }
  }
}

impl std::error::Error for IntlError {}

impl IntlError {
  fn range(message: impl Into<String>) -> IntlError {
    IntlError::Range(message.into())
  }
}

/// The error of a constructor whose data the baked set lacks: an invariant
/// of the generated data (every marker a constructor loads is in it, the
/// build fails otherwise), so reaching it is a data defect.
fn data_error(what: &str, error: impl std::fmt::Debug) -> IntlError {
  IntlError::Range(format!("Intl: the {what} data is missing ({error:?})"))
}
