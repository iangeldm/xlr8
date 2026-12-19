/** Moving between terminals: the swipe on the title bar and the order. */

/** Shorter than this is a tap. */
const SWIPE_PX = 60

/**
 * `1` for the next terminal (swiped left), `-1` for the previous one, `0`
 * when the movement is not a horizontal swipe.
 */
export function swipeStep(dx: number, dy: number): -1 | 0 | 1 {
  if (Math.abs(dx) < SWIPE_PX || Math.abs(dx) < 2 * Math.abs(dy)) return 0
  return dx < 0 ? 1 : -1
}

/** The terminal `step` places from `current`, or `null` past either end. */
export function neighbor(
  tabs: number[],
  current: number | null,
  step: -1 | 1
): number | null {
  const at = current === null ? -1 : tabs.indexOf(current)
  return at < 0 ? null : (tabs[at + step] ?? null)
}

/**
 * Listens for swipes on `bar` only: the terminal below keeps its horizontal
 * scroll. A swipe that starts on a button does not press it.
 */
export function onSwipe(bar: HTMLElement, go: (step: -1 | 1) => void): void {
  let from: [number, number] | null = null
  let swiped = false
  bar.addEventListener("pointerdown", (event) => {
    swiped = false
    from = event.pointerType === "touch" ? [event.clientX, event.clientY] : null
  })
  bar.addEventListener("pointercancel", () => (from = null))
  bar.addEventListener("pointerup", (event) => {
    if (!from) return
    const step = swipeStep(event.clientX - from[0], event.clientY - from[1])
    from = null
    if (!step) return
    swiped = true
    go(step)
  })
  bar.addEventListener(
    "click",
    (event) => {
      if (!swiped) return
      swiped = false
      event.stopPropagation()
    },
    { capture: true }
  )
}
