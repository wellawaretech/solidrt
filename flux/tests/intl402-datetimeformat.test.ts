// The test262 intl402 files of the datetimeformat group (tests/data/test262-intl402/,
// its README names the commit) through the shared runner.
import CASES from "./data/test262-intl402/datetimeformat.json"
import { runGroup, type Case } from "./common/test262"

runGroup(CASES as Case[])
