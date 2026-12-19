---
title: Add the Intl global
description: flux has no Intl, and the locale methods that stand in for it ignore their arguments silently, so an app cannot format a date, a number or a list for its user, compare strings by a locale's rules, or build an i18n layer; add DateTimeFormat, NumberFormat, ListFormat, Collator and PluralRules over ICU4X, with the locale data set as an explicit build choice.
created: 2026-12-19
---

# Add the Intl global

## Symptom

Probed on the flux binary (2026-12-19):

```
typeof Intl                                             -> undefined
(1234.5).toLocaleString("de-DE")                        -> 1234.5
new Date(0).toLocaleDateString("en-US", {month:"long"}) -> 01/01/1970
"a".localeCompare("b", "sv")                            -> -1
```

QuickJS-ng ships no `Intl`. The `toLocale*` methods exist, but they take
no notice of the locale or the options, and they do not say so. That
breaks the rule that a standard name keeps the standard's behaviour: an
app that formats a price for a German user gets an English one, with no
error. An app's date and number display and its translation layer (plural
forms, list joins, sorted names) all stand on `Intl`.

## Done looks like

- `Intl.DateTimeFormat`, `Intl.NumberFormat`, `Intl.ListFormat`,
  `Intl.Collator` and `Intl.PluralRules` exist, with `format`,
  `formatToParts` where the standard has it, `resolvedOptions` and
  `supportedLocalesOf`.
- `Number.prototype.toLocaleString`, `Date.prototype.toLocale*String` and
  `String.prototype.localeCompare` go through them, as the standard
  defines.
- The default locale is `navigator.languages[0]` (ore's locale facility).
- A locale that the build does not carry falls back by the standard's
  lookup, and `resolvedOptions().locale` shows what was used.
- Tests in `flux/tests/` cover each constructor, the fallback, and the
  `toLocale*` methods.
- `packages/flux-types` declares what exists.

## Involves

- ICU4X is the candidate: the Unicode Consortium's Rust ICU, maintained,
  and already in the tree at 2.2 (through the URL crate's IDNA). Its
  formatters cover the five constructors. It meets the dependency rule;
  check its current release first.
- The marshalling goes in `standards_plugins/`, the formatting in a forge
  module that takes and returns plain values.
- The locale data is the size question (see
  [runtime-optimization](runtime-optimization.md)). ICU4X can compile in a
  chosen set of locales, or load data at run time.

## Open

- Which locale data ships by default: all locales, a named set, or the
  app's declared locales only. And whether `Intl` is a module feature
  ([module-feature-flags](module-feature-flags.md)) that a custom runtime
  can leave out.
- `RelativeTimeFormat`, `DisplayNames`, `Segmenter` and `Intl.Locale`:
  in this item or later. They are smaller once the data provider exists.
