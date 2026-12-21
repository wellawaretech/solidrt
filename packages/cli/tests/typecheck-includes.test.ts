// The ambient-declaration sweep of `sol check` (src/check/includes.ts): the
// tsconfig's include roots narrowed to the .d.ts files they cover, so a
// folder outside them (a checked-out repository) is never typechecked.
import { test, expect } from "flux:test"
import { ambientIncludes } from "../src/check/includes.ts"

test("include patterns narrow to the declaration files they cover", () => {
  expect(
    ambientIncludes([
      "src",
      "tests/",
      "lib/**/*",
      "x/*.ts",
      "*",
      "y/**",
      "a.d.ts",
      "b.ts",
      "sub/../types",
      ".",
    ]),
  ).toEqual([
    "src/**/*.d.ts",
    "tests/**/*.d.ts",
    "lib/**/*.d.ts",
    "x/*.d.ts",
    "./*.d.ts",
    "y/**/*.d.ts",
    "a.d.ts",
    "sub/../types/**/*.d.ts",
    "./**/*.d.ts",
  ])
})
