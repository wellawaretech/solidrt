import { Button } from "@solidrt/components"
import { useNavigate } from "@solidrt/router"
import { BookList } from "../book-list"
import { Screen } from "../screen"

export function Home() {
  let navigate = useNavigate()
  return (
    <Screen title="Reading list">
      <Button onPress={() => navigate("/add")}>Add a book</Button>
      <BookList onOpen={(key) => navigate(`/book/${key}`)} />
    </Screen>
  )
}
