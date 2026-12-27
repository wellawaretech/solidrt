// Components template: built with the @solidrt/components framework.
import { render, createLinearGradient, createSignal, windowSize, Logo } from "@solidrt/core"
import { Window, SafeArea, View, Text, Button } from "@solidrt/components"

// Sizes as a part of the window's shorter side, so the screen fits a phone
// in both orientations.
const LOGO_SIZE = 0.4
const TITLE_SIZE = 0.06

function App() {
  let backgroundColor = createLinearGradient(0, 0, 1, 1, [
    { offset: 0, color: "#080b16" },
    { offset: 1, color: "#1d2a52" },
  ])
  let shortSide = () => Math.min(windowSize().width, windowSize().height)
  let [taps, setTaps] = createSignal(0)

  return (
    <Window title="The Solid Runtime" style={{ backgroundColor }}>
      <SafeArea left right>
        <View layout={{ flex: 1, gap: 20, alignItems: "center", justifyContent: "center" }}>
          <Logo size={shortSide() * LOGO_SIZE} animation="once" />
          <Text layout={{ fontSize: shortSide() * TITLE_SIZE }} style={{ color: "#ccc" }}>
            The Solid Runtime
          </Text>
          <Button onPress={() => setTaps(n => n + 1)}>{`Taps: ${taps()}`}</Button>
        </View>
      </SafeArea>
    </Window>
  )
}

render(() => <App />)
