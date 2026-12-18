/** The pairing screen: scan, or type the address and the code. */
import type { PairRequest } from "./client"
import { parsePairLink } from "./protocol"
import { scan } from "./scan"
import { button, el, toast } from "./ui"

export function deviceName(): string {
  const agent = navigator.userAgent
  if (/iPad/.test(agent)) return "iPad"
  if (/iPhone/.test(agent)) return "iPhone"
  if (/Android/.test(agent)) return "Android"
  return "Browser"
}

/** An iPhone or iPad showing the app in Safari, not from the home screen. */
export function needsInstall(): boolean {
  const ios =
    /iPhone|iPad|iPod/.test(navigator.userAgent) ||
    (navigator.maxTouchPoints > 1 && /Macintosh/.test(navigator.userAgent))
  const standalone =
    matchMedia("(display-mode: standalone)").matches ||
    (navigator as { standalone?: boolean }).standalone === true
  return ios && !standalone
}

export function installView(skip: () => void): HTMLElement[] {
  return [
    el("img", { className: "logo", src: "/icon.svg", alt: "" }),
    el("h1", { textContent: "Add xlr8 Remote to your home screen" }),
    el("p", { textContent: "1. Tap Share in Safari." }),
    el("p", { textContent: "2. Tap Add to Home Screen." }),
    el("p", { textContent: "3. Open it from there and scan the code again." }),
    el("p", {
      className: "hint",
      textContent:
        "The installed app keeps its own data, so it has to be paired from there."
    }),
    button("Continue in this browser", skip)
  ]
}

export function pairView(pair: (request: PairRequest) => void): HTMLElement[] {
  const address = el("input", {
    placeholder: "pc.tailnet.ts.net:8443",
    autocapitalize: "off",
    spellcheck: false
  })
  const code = el("input", {
    placeholder: "ABCDE-12345",
    autocapitalize: "characters",
    spellcheck: false
  })
  const name = el("input", { value: deviceName(), maxLength: 40 })
  const request = (host: string, value: string) =>
    pair({ host, code: value, name: name.value.trim() || deviceName() })

  const onScan = () => {
    scan((text) => {
      const target = parsePairLink(text)
      if (!target) return false
      request(target.host, target.code)
      return true
    }).catch(() => toast("The camera is not available."))
  }
  const onSubmit = () => {
    const host = address.value.trim()
    if (!/^[A-Za-z0-9.-]+:\d{1,5}$/.test(host) || !code.value.trim()) {
      toast("Enter the address and the code shown on the computer.")
      return
    }
    request(host, code.value.trim())
  }

  return [
    el("img", { className: "logo", src: "/icon.svg", alt: "" }),
    el("h1", { textContent: "Pair with your computer" }),
    el("p", {
      className: "hint",
      textContent:
        "In xlr8 open Settings → Remote → Pair a device. Tailscale must be connected on both."
    }),
    el("label", { textContent: "This device's name" }, name),
    button("Scan QR", onScan, "button primary"),
    el("h3", { textContent: "Or type it" }),
    el("label", { textContent: "Address" }, address),
    el("label", { textContent: "Code" }, code),
    button("Pair", onSubmit)
  ]
}
