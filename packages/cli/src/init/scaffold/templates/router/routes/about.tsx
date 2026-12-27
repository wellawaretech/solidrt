import { useRouter } from "@solidrt/router"
import { Button } from "../button"

export function About() {
  let router = useRouter()

  return (
    <view flex={1} gap={20} alignItems="center" justifyContent="center">
      <text fontSize={24} color="#ccc">About this app</text>
      <Button label="Back" onTap={() => router.back()} />
    </view>
  )
}
