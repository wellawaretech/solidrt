import { Loading, Show } from "@solidrt/core"
import { Button, Text, View } from "@solidrt/components"
import { useParams } from "@solidrt/router"
import { createBook, removeBook, setRead } from "../books"
import { Screen, useBack } from "../screen"

export function BookDetails() {
  let back = useBack()
  let params = useParams()
  let key = () => params().key ?? ""
  let book = createBook(key)

  async function remove() {
    await removeBook(key())
    await back()
  }

  return (
    <Screen title="Book">
      <Loading fallback={<Text>Loading...</Text>}>
        <Show when={book()} fallback={<Text>This book is not on your list.</Text>}>
          {(row) => (
            <View layout={{ gap: 12, alignItems: "flex-start" }}>
              <Text variant="title">{row().title}</Text>
              <Text>{row().author}</Text>
              <Button onPress={() => setRead(key(), !row().read)}>
                {row().read ? "Mark as not read" : "Mark as read"}
              </Button>
              <Button variant="danger" onPress={remove}>
                Remove
              </Button>
            </View>
          )}
        </Show>
      </Loading>
    </Screen>
  )
}
