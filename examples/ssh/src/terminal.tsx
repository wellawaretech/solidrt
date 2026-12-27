import { createEffect, createSignal, Show, untrack, type Scroll } from "@solidrt/core"
import { Button, ScrollView, Text, TextInput, theme, View } from "@solidrt/components"
import type { Session } from "flux:ssh"
import { ending, output, run, running, stop } from "./remote"

const EXACT = { capitalize: "none", autocorrect: false } as const
// How far above the end the output still follows it, for a rounded offset.
const AT_END_SLACK = 1

export function Terminal(props: { session: Session }) {
  let [line, setLine] = createSignal("uname -a")
  let start = () => {
    if (!running()) run(props.session, line())
  }

  return (
    <View layout={{ flex: 1, gap: 12 }}>
      <View layout={{ flexDirection: "row", alignItems: "center", gap: 12 }}>
        <Text variant="heading" layout={{ flex: 1 }}>
          {props.session.remoteAddress ?? "Connected"}
        </Text>
        <Button variant="secondary" onPress={() => props.session.close()}>
          Disconnect
        </Button>
      </View>
      <View layout={{ flexDirection: "row", alignItems: "center", gap: 12 }}>
        <view label="command" flex={1}>
          <TextInput
            value={line()}
            onInput={setLine}
            onSubmit={start}
            hints={EXACT}
            layout={{ fontFamily: "mono" }}
          />
        </view>
        <Show when={running()} fallback={<Button onPress={start}>Run</Button>}>
          <Button variant="danger" onPress={stop}>
            Stop
          </Button>
        </Show>
      </View>
      <Output />
      <Text muted>{running() ? "Running..." : ending()}</Text>
    </View>
  )
}

// The output of the command. It follows the end, until the user scrolls back.
function Output() {
  let [scroll, setScroll] = createSignal<Scroll>()
  createEffect(
    () => scroll()?.range(),
    (range, before) =>
      untrack(() => {
        let handle = scroll()
        if (!handle || !range) return
        let atEnd = !before || handle.offset().y >= before.y - AT_END_SLACK
        if (atEnd) handle.scrollTo({ y: Infinity, behavior: "instant" })
      }),
  )
  return (
    <ScrollView
      scrollRef={setScroll}
      layout={{ flex: 1, padding: 12 }}
      style={{ backgroundColor: theme.color.surfaceAlt, borderRadius: theme.radius.md }}
    >
      <Text layout={{ fontFamily: "mono" }}>{output()}</Text>
    </ScrollView>
  )
}
