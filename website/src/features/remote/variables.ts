/** The `{{variables}}` of a saved command, filled on the phone. */

const VARIABLE = /\{\{\s*([^{}]+?)\s*\}\}/g

/** A value that lives in the computer's `.env`: never brought to the phone. */
export const usesEnv = (command: string) =>
  [...command.matchAll(VARIABLE)].some((m) => m[1].startsWith("env."))

export function variables(command: string): string[] {
  return [...new Set([...command.matchAll(VARIABLE)].map((m) => m[1]))]
}

export function fill(command: string, values: Record<string, string>): string {
  return command.replace(VARIABLE, (whole, name) => values[name] ?? whole)
}
