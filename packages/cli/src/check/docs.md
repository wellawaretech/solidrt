# sol check

{{ usage check }}

This command builds the app and checks its types. It writes no build output.
Run it in CI.

If you give a file, the command checks that entry. If you give a folder, it
checks every entry in the folder. Without an argument, it checks the current
folder. These are the entries of a folder:

- The app itself: `src/index.tsx`.
- The examples: `examples/*.tsx`, `examples/*/src/index.tsx` and
  `examples/*/tests/*.test.{ts,tsx}`.
- The tests: `tests/*.test.ts` and `tests/*.test.tsx`.

In a monorepo, the command also checks these entries:

- Every example app.
- The examples, the demos and the test files of every package.
- The tests of the Flux runtime.
- The command modules of the CLI itself. It bundles them as bun programs,
  because that is what they are.

Thus, before you push, one command at the root of the repository tells you if
you broke an example.

The dev server runs the same check one time, when it starts. An error in this
check does not stop the dev server.
