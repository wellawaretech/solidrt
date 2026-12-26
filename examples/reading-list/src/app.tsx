import { SafeArea, View } from "@solidrt/components"
import { Outlet } from "@solidrt/router"

export function App() {
  return (
    <SafeArea top={16} bottom={16}>
      <View layout={{ flex: 1, paddingLeft: 16, paddingRight: 16 }}>
        <Outlet />
      </View>
    </SafeArea>
  )
}
