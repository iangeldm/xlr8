/** Files of environment variables show with their values hidden, as in xlr8. */

/** Always as long, so a value's length does not show. */
const DOTS = "••••••••"

const SAMPLE = new Set([
  "example",
  "examples",
  "sample",
  "template",
  "dist",
  "schema"
])

/** Whether `name` is a file with real values: not an example or a template. */
export function holdsValues(name: string): boolean {
  const lower = name.toLowerCase()
  return (
    /^\.env(\..*)?$|\.env$|^\.envrc$|^\.dev\.vars$/.test(lower) &&
    !lower.split(/[.\-_]/).some((part) => SAMPLE.has(part))
  )
}

/** Whether `text` holds `quote` without a backslash before it. */
function closes(text: string, quote: string): boolean {
  for (let i = 0; i < text.length; i++) {
    if (text[i] === "\\") i += 1
    else if (text[i] === quote) return true
  }
  return false
}

/**
 * The lines with every value hidden. Names and comments stay; a commented-out
 * variable and a value over several lines hide too.
 */
export function hiddenLines(lines: string[]): string[] {
  let open: string | null = null
  return lines.map((line) => {
    if (open !== null) {
      if (closes(line, open)) open = null
      return DOTS
    }
    const start = line.trimStart()
    if (!start) return line
    const comment = start.startsWith("#")
    const at = line.indexOf("=")
    if (at < 0) return comment ? line : DOTS
    const value = line.slice(at + 1).trimStart()
    if (!value) return line
    if (!comment && /^["'`]/.test(value) && !closes(value.slice(1), value[0]))
      open = value[0]
    return `${line.slice(0, at)}=${DOTS}`
  })
}
