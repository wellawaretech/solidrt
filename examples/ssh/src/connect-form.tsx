import { createMemo, createSignal, Errored, Loading, Show } from "@solidrt/core"
import { Button, Card, Field, Pressable, SegmentedControl, Text, TextInput, View } from "@solidrt/components"
import { SshError } from "flux:ssh"
import { explain } from "./errors"
import { connectTo } from "./remote"
import { forgetHostKey, getOwnKey, lastServer, type Server } from "./store"

const PORT_WIDTH = 96

// The form goes away during a login. Its fields are here so that they are the
// same when it comes back. The password is not: the user types it again.
let [host, setHost] = createSignal(lastServer.host)
let [port, setPort] = createSignal(String(lastServer.port))
let [username, setUsername] = createSignal(lastServer.username)
let [login, setLogin] = createSignal("key")

export function ConnectForm(props: { problem?: unknown }) {
  let [password, setPassword] = createSignal("")
  let [revealed, setRevealed] = createSignal(false)

  let server = (): Server => ({
    host: host().trim(),
    port: Number(port()),
    username: username().trim(),
  })
  let submit = () => connectTo(server(), login() === "password" ? password() : null)
  let wrongKey = () => props.problem instanceof SshError && props.problem.code === "host-key"

  return (
    <View layout={{ gap: 20 }}>
      <Text variant="heading">Connect to a server</Text>
      <View layout={{ flexDirection: "row", gap: 12 }}>
        <Field label="Host" layout={{ flex: 1 }}>
          <view label="host">
            <TextInput value={host()} onInput={setHost} capitalize="none" autocorrect={false} />
          </view>
        </Field>
        <Field label="Port" layout={{ width: PORT_WIDTH }}>
          <view label="port">
            <TextInput type="number" value={port()} onInput={setPort} />
          </view>
        </Field>
      </View>
      <Field label="User">
        <view label="user">
          <TextInput type="username" value={username()} onInput={setUsername} />
        </view>
      </Field>
      <SegmentedControl
        options={[
          { value: "key", label: "Key of this app" },
          { value: "password", label: "Password" },
        ]}
        value={login()}
        onChange={setLogin}
      />
      <Show when={login() === "password"} fallback={<OwnKey />}>
        <Field label="Password">
          <view label="password">
            <TextInput
              type="password"
              revealed={revealed()}
              value={password()}
              onInput={setPassword}
              onSubmit={submit}
              endContent={
                <Pressable onPress={() => setRevealed((shown) => !shown)}>
                  <Text color="primary">{revealed() ? "Hide" : "Show"}</Text>
                </Pressable>
              }
            />
          </view>
        </Field>
      </Show>
      <Show when={props.problem}>
        <Text color="danger">{explain(props.problem)}</Text>
      </Show>
      <View layout={{ flexDirection: "row", gap: 12 }}>
        <Button onPress={submit}>Connect</Button>
        <Show when={wrongKey()}>
          <Button variant="danger" onPress={() => forgetHostKey(server()).then(submit)}>
            Forget the old key
          </Button>
        </Show>
      </View>
    </View>
  )
}

// The public half of the key of the app, for the user to put on the server.
function OwnKey() {
  let key = createMemo(() => getOwnKey())
  return (
    <Card>
      <Errored fallback={(error) => <Text color="danger">{explain(error())}</Text>}>
        <Loading fallback={<Text muted>Loading the key...</Text>}>
          <Text>Add this line to the file ~/.ssh/authorized_keys on the server:</Text>
          <Text layout={{ fontFamily: "mono" }}>{key().publicKey}</Text>
          <Button
            variant="secondary"
            onPress={() => navigator.clipboard.writeText(key().publicKey)}
          >
            Copy the line
          </Button>
        </Loading>
      </Errored>
    </Card>
  )
}
