import {
  render,
  createLinearGradient,
  createSignal,
  createTap,
  safeArea,
  windowSize,
  Logo,
} from "@solidrt/core"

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
  let tap = createTap({ onTap: () => setTaps(n => n + 1) })

  return (
    <window title="The Solid Runtime">
      <d-rect color={backgroundColor} />
      <view
        flex={1}
        gap={20}
        alignItems="center"
        justifyContent="center"
        paddingTop={safeArea().top}
        paddingBottom={safeArea().bottom}
        paddingLeft={safeArea().left}
        paddingRight={safeArea().right}
      >
        <Logo size={shortSide() * LOGO_SIZE} animation="once" />
        <text fontSize={shortSide() * TITLE_SIZE} color="#ccc">The Solid Runtime</text>
        <view ref={tap.ref} {...tap.handlers} padding={12} cursor="pointer">
          <d-rect color={tap.pressed() ? "#2b5696" : "#3f5494"} radius={8} />
          <text fontSize={18} color="#fff">{`Taps: ${taps()}`}</text>
        </view>
      </view>
    </window>
  )
}

render(() => <App />)
