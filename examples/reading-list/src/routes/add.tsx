import { AddBook } from "../add-book"
import { Screen, useBack } from "../screen"

export function Add() {
  let back = useBack()
  return (
    <Screen title="Add a book">
      <AddBook onAdded={back} />
    </Screen>
  )
}
