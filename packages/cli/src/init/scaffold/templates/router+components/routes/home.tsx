import { createSignal, windowSize, Logo } from "@solidrt/core"
import { View, Text, Button } from "@solidrt/components"
import { useNavigate } from "@solidrt/router"

// Sizes as a part of the window's shorter side, so the screen fits a phone
// in both orientations.
const LOGO_SIZE = 0.4
const TITLE_SIZE = 0.06

export function Home() {
  let navigate = useNavigate()
  let shortSide = () => Math.min(windowSize().width, windowSize().height)
  let [taps, setTaps] = createSignal(0)

  return (
    <View layout={{ flex: 1, gap: 20, alignItems: "center", justifyContent: "center" }}>
      <Logo size={shortSide() * LOGO_SIZE} animation="once" />
      <Text layout={{ fontSize: shortSide() * TITLE_SIZE }} style={{ color: "#ccc" }}>
        The Solid Runtime
      </Text>
      <View layout={{ flexDirection: "row", gap: 12 }}>
        <Button onPress={() => setTaps(n => n + 1)}>{`Taps: ${taps()}`}</Button>
        <Button variant="secondary" onPress={() => navigate("/about")}>About</Button>
      </View>
    </View>
  )
}
