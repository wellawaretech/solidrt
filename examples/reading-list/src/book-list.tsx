import { For, Loading, Show } from "@solidrt/core"
import { Checkbox, Item, ScrollView, Switch, Text, View } from "@solidrt/components"
import { createBooks, setRead } from "./books"
import { hideRead, saveHideRead } from "./settings"

export function BookList(props: { onOpen?: (key: string) => void }) {
  let books = createBooks()
  let shown = () => books().filter((book) => !hideRead() || !book.read)

  return (
    <View layout={{ flex: 1, gap: 12 }}>
      <View layout={{ flexDirection: "row", alignItems: "center", gap: 12 }}>
        <view label="hide finished">
          <Switch value={hideRead()} onChange={saveHideRead} />
        </view>
        <Text>Hide finished books</Text>
      </View>
      <Loading fallback={<Text>Loading...</Text>}>
        <Show when={shown().length > 0} fallback={<Text>No books to show.</Text>}>
          <ScrollView layout={{ flex: 1 }}>
            <For each={shown()} keyed={(book) => book.key}>
              {(book) => (
                <Item
                  startContent={
                    <Checkbox
                      checked={Boolean(book().read)}
                      onChange={(read) => setRead(String(book().key), read)}
                    />
                  }
                  label={book().title}
                  description={book().author}
                  onPress={props.onOpen && (() => props.onOpen?.(String(book().key)))}
                />
              )}
            </For>
          </ScrollView>
        </Show>
      </Loading>
    </View>
  )
}
