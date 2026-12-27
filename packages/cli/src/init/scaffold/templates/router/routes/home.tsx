import { createSignal, windowSize, Logo } from "@solidrt/core"
import { useNavigate } from "@solidrt/router"
import { Button } from "../button"

// Sizes as a part of the window's shorter side, so the screen fits a phone
// in both orientations.
const LOGO_SIZE = 0.4
const TITLE_SIZE = 0.06

export function Home() {
  let navigate = useNavigate()
  let shortSide = () => Math.min(windowSize().width, windowSize().height)
  let [taps, setTaps] = createSignal(0)

  return (
    <view flex={1} gap={20} alignItems="center" justifyContent="center">
      <Logo size={shortSide() * LOGO_SIZE} animation="once" />
      <text fontSize={shortSide() * TITLE_SIZE} color="#ccc">The Solid Runtime</text>
      <view flexDirection="row" gap={12}>
        <Button label={`Taps: ${taps()}`} onTap={() => setTaps(n => n + 1)} />
        <Button label="About" onTap={() => navigate("/about")} />
      </view>
    </view>
  )
}
