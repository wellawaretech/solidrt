// A fixture app for the asset stage's flow and dev tests
// (tests/asset-flows.test.ts, tests/dev-assets.test.ts): it only has to
// bundle; the tests read what was built and served under assets/.

import { render } from "@solidrt/core"

render(() => (
  <window>
    <text>assets</text>
  </window>
))
