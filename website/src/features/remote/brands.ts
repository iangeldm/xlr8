/** The mark of what runs in a terminal, as xlr8's Sessions panel shows it. */
import { icon } from "./icons"
import type { SessionInfo } from "./protocol"
import { el } from "./ui"

const LOGOS: [pattern: RegExp, file: string][] = [
  [/claude/i, "claude.svg"],
  [/codex/i, "codex-dark.svg"],
  [/\bpnpm\b/i, "pnpm-dark.svg"],
  [/powershell|pwsh/i, "powershell.svg"]
]

function logo(text: string): string | undefined {
  return LOGOS.find(([pattern]) => pattern.test(text))?.[1]
}

/** The running command's logo, else the shell's, else a terminal. */
export function brandMark(session: SessionInfo): Element {
  const file = session.command ? logo(session.command) : logo(session.profile)
  if (!file) return icon("terminal")
  return el("img", { className: "icon", src: `/brands/${file}`, alt: "" })
}
