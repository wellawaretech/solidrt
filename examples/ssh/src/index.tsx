// An SSH client: the form for the server, the question about the key of a new
// server, and a screen that runs commands and shows their output as it comes.
import { Match, render, Switch } from "@solidrt/core"
import {
  Button,
  SafeArea,
  ScrollView,
  Spinner,
  Text,
  theme,
  View,
  Window,
} from "@solidrt/components"
import { ConnectForm } from "./connect-form"
import { HostKeyQuestion } from "./host-key-question"
import { cancelLogin, state, type State } from "./remote"
import { Terminal } from "./terminal"

const PADDING = 20
// The widest that the screens become on a large window.
const MAX_WIDTH = 720

// The state when it is `at` this point, for the `when` of a Match.
function when<At extends State["at"]>(at: At) {
  let now = state()
  return now.at === at && (now as Extract<State, { at: At }>)
}

render(() => (
  <Window title="SSH" style={{ backgroundColor: theme.color.background }}>
    <SafeArea top={PADDING} bottom={PADDING} left={PADDING} right={PADDING}>
      <View layout={{ flex: 1, width: "100%", maxWidth: MAX_WIDTH, alignSelf: "center" }}>
        <Switch>
          <Match when={when("form")}>
            {(form) => (
              <ScrollView layout={{ flex: 1 }}>
                <ConnectForm problem={form().problem} />
              </ScrollView>
            )}
          </Match>
          <Match when={when("connecting")}>
            <View layout={{ gap: 20, alignItems: "flex-start" }}>
              <Spinner />
              <Text>Connecting...</Text>
              <Button variant="secondary" onPress={cancelLogin}>
                Cancel
              </Button>
            </View>
          </Match>
          <Match when={when("question")}>
            {(question) => (
              <HostKeyQuestion hostKey={question().hostKey} onAccept={question().accept} />
            )}
          </Match>
          <Match when={when("connected")}>
            {(connected) => <Terminal session={connected().session} />}
          </Match>
        </Switch>
      </View>
    </SafeArea>
  </Window>
))
