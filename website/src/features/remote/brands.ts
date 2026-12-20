/** The mark of what runs in a terminal, as xlr8's Sessions panel shows it. */
import { icon } from "./icons"
import type { SessionInfo } from "./protocol"
import { el } from "./ui"

/** Logos drawn differently on a light background. */
const LIGHT = new Set([
  "bash",
  "codex",
  "copilot",
  "cursor",
  "deno",
  "ollama",
  "openai",
  "opencode",
  "pnpm",
  "qwen",
  "rust"
])

/** For a computer that does not name the logo itself. */
const GUESSES: [pattern: RegExp, name: string][] = [
  [/claude/i, "claude"],
  [/codex/i, "codex"],
  [/\bpnpm\b/i, "pnpm"],
  [/powershell|pwsh/i, "powershell"],
  [/\bbash\b/i, "bash"]
]

function guess(text: string): string | undefined {
  return GUESSES.find(([pattern]) => pattern.test(text))?.[1]
}

/** The logo of a brand name, in the variant for the current theme. */
export function brandFile(name: string): string {
  const light = document.documentElement.style.colorScheme === "light"
  return `/brands/${name}${light && LIGHT.has(name) ? "-light" : ""}.svg`
}

/** The running command's logo, else the shell's, else a terminal. */
export function brandMark(session: SessionInfo): Element {
  const name =
    session.brand ?? guess(session.command ? session.command : session.profile)
  if (!name || !/^[a-z]+$/.test(name)) return icon("terminal")
  return el("img", { className: "icon", src: brandFile(name), alt: "" })
}
