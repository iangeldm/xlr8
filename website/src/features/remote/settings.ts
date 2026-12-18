/** The Settings section. */
import { getStorageItem, setStorageItem } from "@/libs/storage"
import { unsupported } from "./lock"
import type { Identity } from "./store"
import type { Preferences } from "./terminal-view"
import { button, el } from "./ui"

const KEY = "xlr8-remote-preferences"

export function loadPreferences(): Preferences {
  return getStorageItem<Preferences>(KEY, {
    fontSize: 14,
    fitWidth: false,
    autoFit: true
  })
}

export interface SettingsActions {
  /** Whether the computer asks for the lock. */
  locked: boolean
  setLock(on: boolean): Promise<void>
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
  const autoFit = el("input", {
    type: "checkbox",
    checked: preferences.autoFit !== false
  })
  autoFit.onchange = () => {
    preferences.autoFit = autoFit.checked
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
  const lock = el("input", {
    type: "checkbox",
    checked: actions.locked,
    disabled: true
  })
  const why = el("p", { className: "hint" })
  void unsupported().then((reason) => {
    // Turning it off stays possible from an unlocked session.
    lock.disabled = reason !== null && !actions.locked
    why.textContent = reason ?? "Asked after five minutes away."
  })
  lock.onchange = () => {
    lock.disabled = true
    void actions.setLock(lock.checked)
  }
  const forget = () => {
    if (
      window.confirm(
        "Forget this computer? Also revoke this device in xlr8's settings."
      )
    )
      actions.forget()
  }

  const card = (title: string, ...rows: HTMLElement[]) => [
    el("h3", { textContent: title }),
    el("div", { className: "card" }, ...rows)
  ]
  const row = (text: string, control: HTMLElement) =>
    el(
      "label",
      { className: "row" },
      el("span", { textContent: text }),
      control
    )

  return [
    el("h1", { textContent: "Settings" }),
    ...card(
      "Terminal",
      el(
        "label",
        { className: "row stack" },
        el("span", {}, "Font size: ", value),
        size
      ),
      row("Resize terminals to this screen", autoFit),
      row("Shrink text to fit the width", fit)
    ),
    ...card("Security", row("Lock with Face ID or PIN", lock)),
    why,
    ...card(
      "This device",
      el(
        "label",
        { className: "row stack" },
        el("span", { textContent: "Device name" }),
        name
      ),
      el("p", {
        className: "row hint",
        textContent: `Paired with ${identity.host}.`
      })
    ),
    button("Forget this computer", forget, "button destructive")
  ]
}
