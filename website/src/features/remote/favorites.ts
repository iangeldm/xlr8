/**
 * Favorite commands. They live on the phone only: xlr8 never hears of them.
 */

export const MAX_FAVORITES = 100

/**
 * `list` with `command` added at the front, or removed when it was there.
 * `null` when it is full.
 */
export function toggleFavorite(
  list: string[],
  command: string
): string[] | null {
  if (list.includes(command)) return list.filter((c) => c !== command)
  return list.length < MAX_FAVORITES ? [command, ...list] : null
}

/** The favorites holding every word of `query`, in any case. */
export function filterFavorites(list: string[], query: string): string[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean)
  return list.filter((command) => {
    const text = command.toLowerCase()
    return words.every((word) => text.includes(word))
  })
}
