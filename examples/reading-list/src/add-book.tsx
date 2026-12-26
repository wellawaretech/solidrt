import { createMemo, createSignal, Errored, For, Loading } from "@solidrt/core"
import { Button, Item, ScrollView, Spinner, Text, TextInput, View } from "@solidrt/components"
import { addBook, searchBooks, type Book } from "./books"

export function AddBook(props: { onAdded?: () => void }) {
  let [text, setText] = createSignal("")
  let [search, setSearch] = createSignal("")
  let results = createMemo(() => (search() ? searchBooks(search()) : []))

  async function add(book: Book) {
    await addBook(book)
    props.onAdded?.()
  }

  return (
    <View layout={{ flex: 1, gap: 12 }}>
      <Text>Title or author</Text>
      <View layout={{ flexDirection: "row", alignItems: "center", gap: 12 }}>
        <TextInput
          autoFocus
          onInput={setText}
          onSubmit={setSearch}
          layout={{ flex: 1 }}
        />
        <Button onPress={() => setSearch(text())}>Search</Button>
      </View>
      <Errored
        fallback={(error, reset) => (
          <View layout={{ gap: 12, alignItems: "flex-start" }}>
            <Text>{`The search failed: ${error()}`}</Text>
            <Button onPress={reset}>Try again</Button>
          </View>
        )}
      >
        <Loading on={search()} fallback={<Spinner />}>
          <ScrollView layout={{ flex: 1 }}>
            <For each={results()}>
              {(book) => (
                <Item
                  label={book.title}
                  description={book.author}
                  endContent={<Button onPress={() => add(book)}>Add</Button>}
                />
              )}
            </For>
          </ScrollView>
        </Loading>
      </Errored>
    </View>
  )
}
