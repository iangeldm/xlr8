/** The Settings section. */
import { getStorageItem, setStorageItem } from "@/libs/storage"
import type { Identity } from "./store"
import type { Preferences } from "./terminal-view"
import { button, el } from "./ui"

const KEY = "xlr8-remote-preferences"

export function loadPreferences(): Preferences {
  return getStorageItem<Preferences>(KEY, { fontSize: 14, fitWidth: false })
}

export interface SettingsActions {
  rename(name: string): void
  forget(): void
}

export function settingsView(
  identity: Identity,
  preferences: Preferences,
  actions: SettingsActions
): HTMLElement[] {
  const save = () => setStorageItem(KEY, preferences)
  const value = el("span", { textContent: `${preferences.fontSize} px` })
  const size = el("input", {
    type: "range",
    min: "8",
    max: "24",
    value: String(preferences.fontSize)
  })
  size.oninput = () => {
    preferences.fontSize = Number(size.value)
    value.textContent = `${preferences.fontSize} px`
    save()
  }
  const fit = el("input", {
    type: "checkbox",
    checked: preferences.fitWidth
  })
  fit.onchange = () => {
    preferences.fitWidth = fit.checked
    save()
  }
  const name = el("input", { value: identity.name, maxLength: 40 })
  name.onchange = () => {
    if (name.value.trim()) actions.rename(name.value.trim())
  }
  const forget = () => {
    if (
      window.confirm(
        "Forget this computer? Also revoke this device in xlr8's settings."
      )
    )
      actions.forget()
  }

  return [
    el("h1", { textContent: "Settings" }),
    el("label", {}, el("span", {}, "Font size: ", value), size),
    el("label", { className: "row", textContent: "Fit to width" }, fit),
    el("label", { textContent: "Device name" }, name),
    el("p", {
      className: "hint",
      textContent: `Paired with ${identity.host}.`
    }),
    button("Forget this computer", forget)
  ]
}
