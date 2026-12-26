// The settings of the app, in a JSON file in its storage.
import { createSignal } from "@solidrt/core"
import { file } from "flux:fs"

let settingsFile = file("settings.json")
let saved = (await settingsFile.exists()) ? await settingsFile.json() : {}

let [hideRead, setHideRead] = createSignal<boolean>(saved.hideRead ?? false)
export { hideRead }

export async function saveHideRead(hide: boolean) {
  setHideRead(hide)
  await settingsFile.write(JSON.stringify({ hideRead: hide }))
}
