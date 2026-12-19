/**
 * Stop and Restart of what runs in a terminal. Both are what a person would
 * type: Ctrl+C, and the same command again once the prompt is back.
 */

/** Agents take a second Ctrl+C to leave; a server is gone before it. */
const AGAIN_MS = 700
const GIVE_UP_MS = 6000

export interface Process {
  /** The command now running, `null` at the prompt. */
  update(command: string | null): void
  stop(): void
  restart(): void
  destroy(): void
}

export function processControl(
  interrupt: () => void,
  run: (command: string) => void,
  fail: (message: string) => void
): Process {
  let running: string | null = null
  let again = 0
  let giveUp = 0
  /** The command to start again once the current one has ended. */
  let pending: string | null = null

  const clear = () => {
    window.clearTimeout(again)
    window.clearTimeout(giveUp)
  }
  const stop = () => {
    clear()
    interrupt()
    if (running === null) return
    again = window.setTimeout(() => {
      if (running !== null) interrupt()
    }, AGAIN_MS)
    giveUp = window.setTimeout(() => {
      if (running === null) return
      pending = null
      fail("It is still running. Press Stop again.")
    }, GIVE_UP_MS)
  }

  return {
    update: (command) => {
      running = command
      if (command !== null) return
      clear()
      if (pending !== null) run(pending)
      pending = null
    },
    stop: () => {
      pending = null
      stop()
    },
    restart: () => {
      if (running === null) return
      pending = running
      stop()
    },
    destroy: () => {
      clear()
      pending = null
    }
  }
}
