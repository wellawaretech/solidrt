import { View, Text, Button } from "@solidrt/components"
import { useRouter } from "@solidrt/router"

export function About() {
  let router = useRouter()

  return (
    <View layout={{ flex: 1, gap: 20, alignItems: "center", justifyContent: "center" }}>
      <Text layout={{ fontSize: 24 }} style={{ color: "#ccc" }}>
        About this app
      </Text>
      <Button onPress={() => router.back()}>Back</Button>
    </View>
  )
}
