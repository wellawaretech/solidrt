import { Button, Card, Text, View } from "@solidrt/components"
import type { HostKey } from "flux:ssh"
import { cancelLogin } from "./remote"

// The question of the first connection to a server. The login data is still
// on the device while it is on the screen.
export function HostKeyQuestion(props: { hostKey: HostKey; onAccept: () => void }) {
  return (
    <View layout={{ gap: 20 }}>
      <Text variant="heading">Is this your server?</Text>
      <Text>This is the first connection to this server. Its key has this fingerprint:</Text>
      <Card>
        <Text variant="label">{props.hostKey.type}</Text>
        <Text layout={{ fontFamily: "mono" }}>{props.hostKey.fingerprint}</Text>
      </Card>
      <Text muted>
        To see the fingerprints on the server, run this command there: ssh-keygen -l -f with the
        name of a file /etc/ssh/ssh_host_*_key.pub.
      </Text>
      <View layout={{ flexDirection: "row", gap: 12 }}>
        <Button onPress={props.onAccept}>Yes, connect</Button>
        <Button variant="secondary" onPress={cancelLogin}>
          No
        </Button>
      </View>
    </View>
  )
}
