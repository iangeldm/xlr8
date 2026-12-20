/**
 * A view of the computer beside the terminal (Files, Changes, Web, Project).
 * It lives while it is on screen and asks only for what it shows.
 */
import type { ServerMessage } from "./protocol"

export interface Panel {
  nodes: HTMLElement[]
  message(message: ServerMessage): void
  /** Asks again: after a reconnection. */
  refresh(): void
  /** A binary piece of a file. */
  chunk?(seq: number, offset: number, data: Uint8Array): void
  destroy?(): void
}

export type PanelName = "files" | "changes" | "web" | "project"
