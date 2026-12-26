// Painting is uniform across primitives: the `color` prop sets the paint (a CSS
// color string or a gradient). There is no fill / stroke / background prop. To
// outline a shape instead of filling it, set drawStyle="stroke" and
// strokeWidth; "stroke-and-fill" does both. The same color prop styles <text>,
// alongside fontSize / fontWeight / fontFamily, and a text's line is its
// `outline`: under the letters, outside their edge, and never through them,
// so a transparent text is hollow and a faded one still hides the line beneath
// it. `blendMode` combines a whole text, outline included, with what is behind
// it. The disc moves behind the texts, so every one of these shows at a glance.
import { createLinearGradient, createSignal, onFrame, render } from "@solidrt/core"

const WIDTH = 460
const DISC = 150
// The disc crosses the texts and comes back in this time (milliseconds).
const SWING_MS = 5000
const LINE_HEIGHT = 58

const GOLD = createLinearGradient(0, 0, 0, 1, [
  { offset: 0, color: "#fde047" },
  { offset: 1, color: "#ea580c" },
])

function Title(props: { text: string; color: string | typeof GOLD; outline?: { color: string; width: number }; blendMode?: "difference" }) {
  return (
    <text fontSize={40} fontWeight={800} color={props.color} outline={props.outline} blendMode={props.blendMode}>
      {props.text}
    </text>
  )
}

function App() {
  let [x, setX] = createSignal(0)
  onFrame(tick => setX(((1 - Math.cos((tick / SWING_MS) * 2 * Math.PI)) / 2) * (WIDTH - DISC)))
  return (
    <window alignItems="center" justifyContent="center" gap={24}>
      <d-rect color="#0f172a" />
      <view flexDirection="row" gap={16}>
        <rect width={150} height={56} radius={12} color="#3366b3" />
        <oval width={110} height={56} drawStyle="stroke" strokeWidth={4} color="#93c5fd" />
        <rect width={150} height={56} radius={12} drawStyle="stroke" strokeWidth={4} color={GOLD} />
      </view>
      <view width={WIDTH} height={LINE_HEIGHT * 5} justifyContent="space-between">
        <view position="absolute" left={0} top={(LINE_HEIGHT * 5 - DISC) / 2} x={x()}>
          <oval width={DISC} height={DISC} color="#0d9488" />
        </view>
        <Title text="Filled" color="#f8fafc" />
        <Title text="Outlined" color={GOLD} outline={{ color: "#7c2d12", width: 3 }} />
        <Title text="Hollow" color="transparent" outline={{ color: "#f8fafc", width: 1.5 }} />
        <Title text="Faded, line whole" color="#f8fafc40" outline={{ color: "#f472b6", width: 2 }} />
        <Title text="Difference" color="#f8fafc" blendMode="difference" />
      </view>
    </window>
  )
}

render(() => <App />)
