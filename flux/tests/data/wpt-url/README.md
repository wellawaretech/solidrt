# The WPT URL test data

`urltestdata.json` and `setters_tests.json` are the URL Standard's test data
from web-platform-tests (`url/resources/`), copied unchanged at commit
`d761fb6ff0d1c1f7b2b66931708254fc58977a28` of
https://github.com/web-platform-tests/wpt (taken 2026-12-20). `LICENSE.md`
is that repository's licence (BSD-3-Clause).

`flux/tests/url-wpt.test.ts` runs every case through the `URL` global.
`expected-failures.json` lists the cases where the `url` crate (forge's pin)
differs from the standard: a constructor case by its `input` and `base`, a
setter case by its `attribute`, `href` and `new_value`. The test fails on a
case outside the list that fails, and on a listed case that passes.

To update: copy the two files from a newer commit, change the commit above,
run the test, and bring the list in line with what it reports.
