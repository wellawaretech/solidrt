#!/usr/bin/env bun

// Generates the baked en-US locale data of forge::intl
// (forge/src/intl/data/), checked in and regenerated with every ICU4X
// bump. A developer step: the generator downloads CLDR, the ICU export
// and the tz database at the tags below when it runs; a build fetches
// nothing.
//
//   bun scripts/gen-intl-data.ts [--datagen <path to icu4x-datagen>]
//
// The generator is installed with
//
//   cargo install icu4x-datagen --version 2.4.0 --locked
//
// (no `unstable`: every marker below is a stable one). The script refuses
// any other version: the data must match the ICU4X crates forge pins.

import { spawnSync } from "node:child_process"
import { copyFileSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs"
import { tmpdir } from "node:os"
import { dirname, join, resolve } from "node:path"
import { fileURLToPath } from "node:url"

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..")
const OUT = join(ROOT, "forge/src/intl/data")

// The generator version, equal to the ICU4X crates forge pins.
const DATAGEN_VERSION = "2.4.0"
// The source tags ICU4X 2.4 names as tested (icu_provider_source), written
// out so that a run does not depend on "latest".
const CLDR_TAG = "49.0.0"
const ICUEXPORT_TAG = "release-79.1rc"
const TZDB_TAG = "2026e"
// The one locale the data carries (forge::intl's available locales).
const LOCALES = ["en-US"]
// The highest ASCII code point.
const ASCII_MAX = 0x7f

// Every data marker a forge::intl constructor loads. A constructor added
// later fails to compile until its marker is here: the baked provider does
// not implement it.
const MARKERS = [
  "DatetimeNamesDayperiodV1",
  "DatetimeNamesMonthGregorianV1",
  "DatetimeNamesWeekdayV1",
  "DatetimeNamesYearGregorianV1",
  "DatetimePatternsDateGregorianV1",
  "DatetimePatternsGlueV1",
  "DatetimePatternsTimeV1",
  "DecimalDigitsV1",
  "DecimalSymbolsV1",
  "LocaleAliasesV1",
  "LocaleLikelySubtagsExtendedV1",
  "LocaleLikelySubtagsLanguageV1",
  "LocaleLikelySubtagsScriptRegionV1",
  "TimezoneIdentifiersIanaCoreV1",
  "TimezoneIdentifiersIanaExtendedV1",
  "TimezoneNamesCitiesOverrideV1",
  "TimezoneNamesCitiesRootV1",
  "TimezoneNamesEssentialsV1",
  "TimezoneNamesGenericLongV1",
  "TimezoneNamesGenericShortV1",
  "TimezoneNamesLocationsOverrideV1",
  "TimezoneNamesLocationsRootV1",
  "TimezoneNamesSpecificLongV1",
  "TimezoneNamesSpecificShortV1",
  "TimezoneNamesStandardLongV1",
  "TimezonePeriodsV1",
]

let args = process.argv.slice(2)
let datagen = "icu4x-datagen"
for (let i = 0; i < args.length; i++) {
  if (args[i] === "--datagen" && args[i + 1] !== undefined) {
    datagen = args[++i]
  } else {
    console.error(`Unknown argument: ${args[i]}`)
    console.error("Usage: bun scripts/gen-intl-data.ts [--datagen <path to icu4x-datagen>]")
    process.exit(2)
  }
}

let version = spawnSync(datagen, ["--version"], { encoding: "utf8" })
if (version.error || version.status !== 0) {
  console.error(`Cannot run ${datagen}: ${version.error?.message ?? version.stderr}`)
  process.exit(1)
}
let found = version.stdout.trim().split(/\s+/).pop()
if (found !== DATAGEN_VERSION) {
  console.error(`The data needs icu4x-datagen ${DATAGEN_VERSION}, found ${found}`)
  process.exit(1)
}

// The generator deletes its output directory first, so it writes to a
// directory of its own and the files are copied over; the README stays.
let scratch = mkdtempSync(join(tmpdir(), "intl-data-"))
let generated = join(scratch, "data")
let run = spawnSync(
  datagen,
  [
    "--format",
    "baked",
    "--pretty",
    "--use-separate-crates",
    "--no-internal-fallback",
    "--deduplication",
    "none",
    "--locales",
    ...LOCALES,
    "--cldr-tag",
    CLDR_TAG,
    "--icuexport-tag",
    ICUEXPORT_TAG,
    "--tzdb-tag",
    TZDB_TAG,
    "--attribute-filter",
    "numbering_system=/^latn$/",
    "--markers",
    ...MARKERS,
    "--out",
    generated,
  ],
  { stdio: "inherit" },
)
let failure = copyOut()
rmSync(scratch, { recursive: true, force: true })
if (failure) {
  console.error(failure)
  process.exit(1)
}

function copyOut(): string | undefined {
  if (run.error || run.status !== 0)
    return `icu4x-datagen failed: ${run.error?.message ?? `exit ${run.status}`}`
  // The checked-in files are ASCII only (CLAUDE.md): the generator escapes
  // what is not; a file that is not means a generator change to look at.
  let names = readdirSync(generated)
  for (let name of names) {
    let bytes = readFileSync(join(generated, name))
    if (bytes.some((byte) => byte > ASCII_MAX)) return `Not ASCII: ${name}`
  }
  mkdirSync(OUT, { recursive: true })
  for (let name of readdirSync(OUT, { withFileTypes: true })) {
    if (name.isFile() && name.name !== "README.md") rmSync(join(OUT, name.name))
  }
  for (let name of names) copyFileSync(join(generated, name), join(OUT, name))
  console.log(`Wrote ${names.length} files to ${OUT}`)
  return undefined
}
