// The Connect screen's Nearby card: the dev servers on this network, listed
// while the screen is open. A press dials the address that the row shows. It
// is not there where the OS has no service discovery.
import { For, Show, onCleanup } from "solid-js"
import { availability, createSignal } from "@solidrt/core"
import { Card, Item, Text, View, space } from "@solidrt/components"
import { followServers, type NearbyServer } from "./nearby"

export function NearbyCard(props: { onConnect: (address: string) => void }) {
  return (
    <Show when={availability("discovery") !== "unavailable"}>
      <NearbyList onConnect={(address) => props.onConnect(address)} />
    </Show>
  )
}

function NearbyList(props: { onConnect: (address: string) => void }) {
  let [servers, setServers] = createSignal<NearbyServer[]>([])
  onCleanup(followServers(setServers))

  return (
    <Card title="Nearby">
      <Show
        when={servers().length > 0}
        fallback={
          <Text variant="body" muted>
            No dev server found yet. Start one with --lan on this network.
          </Text>
        }
      >
        <View layout={{ flexDirection: "column", gap: space("sm") }}>
          <For each={servers()} keyed={(server) => server.name}>
            {(server) => (
              <Item
                label={server().project}
                description={`${server().computer} - ${server().address}`}
                onPress={() => props.onConnect(server().address)}
              />
            )}
          </For>
        </View>
      </Show>
    </Card>
  )
}
