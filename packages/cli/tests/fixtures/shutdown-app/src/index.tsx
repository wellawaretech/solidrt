// A fixture app for the dev server's shutdown tests
// (tests/dev-server-shutdown.test.ts, tests/dev-server-run-shutdown.test.ts):
// the smallest app a server bundles and a client shows, so a test measures
// the server's stop and nothing of the app's.

import { render } from "@solidrt/core"

render(() => (
  <window>
    <text>shutdown fixture</text>
  </window>
))
