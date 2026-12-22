# The test262 intl402 subset

The test files of test262's `test/intl402` directories that the flux Intl
covers: `Intl`, `DateTimeFormat` and the top-level files, 336 files, with
the harness files they include. Taken at
commit `3bdf15a6e251c469fea90cc613486b84272785a7` of
https://github.com/tc39/test262 (2026-12-22). `LICENSE` is that
repository's licence (BSD).

- `<group>.json`: the files of one group, each with its path under
  `test/intl402`, its `includes`, `features` and `flags`, and its source
  unchanged (characters past ASCII as `\u` escapes of the JSON).
- `harness.json`: the harness files by name, unchanged but for one line:
  `testWithIntlConstructors` in `testIntl.js` runs its function on
  `Intl.Collator` and `Intl.NumberFormat` first, which flux leaves out, so
  the vendoring script keeps only `DateTimeFormat` in that list
  (`HARNESS_PATCHES`); the files that use it then test the constructor
  flux has.
- `expected-failures.json`: `features` that are not run, each with its
  reason, and the `files` that fail, each with its reason (another locale,
  a left-out part or option, a divergence of ICU4X from ICU4C).

`flux/tests/intl402-<group>.test.ts` runs each file in an engine of its
own through `flux/tests/common/test262.ts`. A file outside the list that
fails is a regression; a listed file that passes fails too, so the list
stays true. `flux/tests/intl402-list.test.ts` checks that every listed
file and feature is in the data.

To update: run `bun scripts/vendor-test262-intl402.ts <test262 checkout>`
on a newer commit, change the commit above, run the tests, and bring the
list in line with what they report.
