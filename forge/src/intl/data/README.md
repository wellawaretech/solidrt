# The baked en-US data of forge::intl

Generated, not written: every `*.rs.data` file and `mod.rs` here come
from `icu4x-datagen`, and `src/intl/provider.rs` includes them. Do not edit
them by hand.

- Generate with `bun scripts/gen-intl-data.ts [--datagen <path>]`. The
  script runs `icu4x-datagen --format baked` for the locale `en-US`, the
  markers forge::intl loads, and fixed source tags: CLDR 49.0.0, the ICU
  export release-79.1rc, the tz database 2026e. It refuses a generator
  other than the ICU4X version forge pins.
- Install the generator with `cargo install icu4x-datagen --version
  2.4.0 --locked`.
- Regenerate with every ICU4X bump. The generator downloads its sources
  when it runs; a build fetches nothing.
- A constructor that needs a marker the list does not hold fails to
  compile: add the marker to `MARKERS` in the script and regenerate.

The data is CLDR's (Unicode License v3), listed in the third-party
notices.
