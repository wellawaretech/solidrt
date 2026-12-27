// A button from core primitives: a laid-out view with a painted underlay.
import { createTap } from "@solidrt/core"

export function Button(props: { label: string; onTap: () => void }) {
  let tap = createTap({ onTap: () => props.onTap() })

  return (
    <view ref={tap.ref} {...tap.handlers} padding={12} cursor="pointer">
      <d-rect color={tap.pressed() ? "#2b5696" : "#3f5494"} radius={8} />
      <text fontSize={18} color="#fff">{props.label}</text>
    </view>
  )
}
