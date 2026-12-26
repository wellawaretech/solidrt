import { Show } from "@solidrt/core"
import { Button, Text, View } from "@solidrt/components"
import { useRouter } from "@solidrt/router"

// Goes back. When there is no screen below this one, for example after a link
// started the app, it goes to the list.
export function useBack() {
  let router = useRouter()
  return async () => {
    if (!(await router.back())) await router.navigate("/", { reset: true })
  }
}

// The title of a screen, a back button on all screens except the list, and
// the content.
export function Screen(props: { title: string; children?: any }) {
  let router = useRouter()
  let back = useBack()
  return (
    <View layout={{ flex: 1, gap: 16 }}>
      <View layout={{ flexDirection: "row", alignItems: "center", gap: 12 }}>
        <Show when={router.location()?.path !== "/"}>
          <Button variant="ghost" onPress={back}>
            Back
          </Button>
        </Show>
        <Text variant="heading">{props.title}</Text>
      </View>
      {props.children}
    </View>
  )
}
