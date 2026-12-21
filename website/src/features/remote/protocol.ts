/**
 * Protocol version 3 between the web app and xlr8 (SPEC 29, 30, 33). The
 * fixtures of `tests/fixtures/remote/` are checked here and by xlr8.
 */

export const PROTOCOL = 3

/**
 * The version to speak with a computer that speaks `server`, or `null` when
 * this app is too old for it. An older computer closes the connection on a
 * message it does not know, so what came later is not offered to it.
 */
export function negotiate(server: number): number | null {
  return server >= 1 && server <= PROTOCOL ? server : null
}

/** Binary frame types. */
export const FRAME_SNAPSHOT = 0
export const FRAME_DATA = 1
/** A piece of a file: its `tab` is the request's `seq`. */
export const FRAME_FILE = 2

export type Permission = "full" | "read_only"

export interface SessionInfo {
  tab: number
  title: string
  profile: string
  cwd: string
  command: string | null
  activity: boolean
  /** The logo xlr8 shows for it; missing from computers older than 1.9. */
  brand?: string | null
  /** An SSH terminal: it has no folder of this computer (xlr8 1.12). */
  ssh?: boolean
}

export interface GroupInfo {
  group: number
  name: string
  sessions: SessionInfo[]
}

export interface ThemeColors {
  background: string
  foreground: string
  cursor: string
  selection: string
  ansi: string[]
  panel: string
  border: string
  muted: string
  accent: string
  dark: boolean
}

export interface HistoryItem {
  command: string
  /** Used before in the open terminal's project. */
  project: boolean
}

export interface BlockItem {
  id: number
  command: string
  state: "running" | "succeeded" | "failed" | "interrupted"
  exit: number | null
  duration_ms: number | null
  cwd: string
}

export interface DirEntry {
  name: string
  dir: boolean
  size: number
}

export interface ChangeItem {
  path: string
  staged: string | null
  unstaged: string | null
  staged_stat: [number, number] | null
  unstaged_stat: [number, number] | null
}

export interface GraphItem {
  hash: string
  subject: string
  author: string
  time: number
  refs: string[]
  lane: number
  /** `[from lane, to lane, kind]`: 0 passes, 1 into the dot, 2 out of it. */
  edges: [number, number, number][]
}

export interface CommitItem {
  path: string
  stat: [number, number] | null
}

export interface ProjectItem {
  group: string
  name: string
  command: string
  defaults: Record<string, string>
}

export interface PortItem {
  port: number
  process: string
  terminal: string
  shared: boolean
}

export type ServerMessage =
  | { t: "challenge"; protocol: number; nonce: string; host: string }
  | {
      t: "pair_result"
      ok: boolean
      device_id: string | null
      error: string | null
    }
  | { t: "unlock"; challenge: string; credential_id: string }
  | {
      t: "ready"
      device_id: string
      permission: Permission
      lock: boolean
      pc: string
    }
  | ({ t: "theme" } & ThemeColors)
  | { t: "sessions"; groups: GroupInfo[]; profiles: string[] }
  | { t: "size"; tab: number; cols: number; rows: number; fitted: boolean }
  | { t: "history"; seq: number; entries: HistoryItem[]; paused: boolean }
  | { t: "blocks"; tab: number; integrated: boolean; items: BlockItem[] }
  | {
      t: "output"
      seq: number
      tab: number
      block: number
      text: string
      truncated: boolean
      gone: boolean
    }
  | {
      t: "dir"
      seq: number
      root: string
      path: string
      entries: DirEntry[]
      truncated: boolean
    }
  | { t: "changes"; seq: number; branch: string; files: ChangeItem[] }
  | {
      t: "diff"
      seq: number
      path: string
      text: string
      truncated: boolean
    }
  | { t: "log"; seq: number; commits: GraphItem[] }
  | {
      t: "commit"
      seq: number
      hash: string
      message: string
      files: CommitItem[]
    }
  | { t: "project"; seq: number; items: ProjectItem[]; missing: string[] }
  | {
      t: "ports"
      seq: number
      sharing: boolean
      host: string
      ports: PortItem[]
    }
  | { t: "closed"; reason: string }
  | { t: "error"; seq: number | null; code: string; message: string }

export interface KeyPress {
  key: string
  ctrl?: boolean
  alt?: boolean
  shift?: boolean
}

/** Messages with an effect carry a `seq`; the client adds it. */
export type Command =
  | {
      t: "lock_set"
      credential: { id: string; public_key: string } | null
    }
  | { t: "open"; tab: number }
  | { t: "leave" }
  | { t: "key"; tab: number; press: KeyPress }
  | { t: "run"; tab: number; text: string }
  | { t: "paste"; tab: number; text: string }
  | { t: "fit"; tab: number; cols: number; rows: number }
  | { t: "unfit" }
  | { t: "new"; group: number | null; profile: string }
  | { t: "close"; tab: number }
  | { t: "history"; tab: number; query: string }
  | { t: "blocks"; tab: number; on: boolean }
  | { t: "output"; tab: number; block: number }
  | { t: "scroll"; tab: number; lines: number }
  | { t: "list"; tab: number; path: string }
  | { t: "read"; tab: number; path: string; offset: number }
  | { t: "changes"; tab: number }
  | {
      t: "diff"
      tab: number
      path: string
      staged: boolean
      commit: string | null
    }
  | { t: "log"; tab: number }
  | { t: "commit"; tab: number; hash: string }
  | { t: "project"; tab: number }
  | { t: "ports" }
  | { t: "share"; port: number }
  | { t: "unshare"; port: number }
  | { t: "kill"; port: number }

export type ClientMessage =
  | (Command & { seq: number })
  | {
      t: "pair"
      protocol: number
      code: string
      name: string
      public_key: string
    }
  | {
      t: "auth"
      protocol: number
      device_id: string
      signature: string
      name?: string
    }
  | {
      t: "unlock"
      authenticator_data: string
      client_data: string
      signature: string
    }

type Kind = "string" | "number" | "boolean" | "array" | "object"

const SERVER_FIELDS: Record<ServerMessage["t"], Record<string, Kind>> = {
  challenge: { protocol: "number", nonce: "string", host: "string" },
  pair_result: { ok: "boolean" },
  unlock: { challenge: "string", credential_id: "string" },
  ready: {
    device_id: "string",
    permission: "string",
    lock: "boolean",
    pc: "string"
  },
  theme: {
    background: "string",
    foreground: "string",
    cursor: "string",
    selection: "string",
    ansi: "array",
    panel: "string",
    border: "string",
    muted: "string",
    accent: "string",
    dark: "boolean"
  },
  sessions: { groups: "array", profiles: "array" },
  size: { tab: "number", cols: "number", rows: "number", fitted: "boolean" },
  history: { seq: "number", entries: "array", paused: "boolean" },
  blocks: { tab: "number", integrated: "boolean", items: "array" },
  output: {
    seq: "number",
    tab: "number",
    block: "number",
    text: "string",
    truncated: "boolean",
    gone: "boolean"
  },
  dir: {
    seq: "number",
    root: "string",
    path: "string",
    entries: "array",
    truncated: "boolean"
  },
  changes: { seq: "number", branch: "string", files: "array" },
  diff: {
    seq: "number",
    path: "string",
    text: "string",
    truncated: "boolean"
  },
  log: { seq: "number", commits: "array" },
  commit: {
    seq: "number",
    hash: "string",
    message: "string",
    files: "array"
  },
  project: { seq: "number", items: "array", missing: "array" },
  ports: { seq: "number", sharing: "boolean", host: "string", ports: "array" },
  closed: { reason: "string" },
  error: { code: "string", message: "string" }
}

function kindOf(value: unknown): string {
  return Array.isArray(value) ? "array" : typeof value
}

/** The message in `text`, or `null` when it is not one of the protocol's. */
export function parseServerMessage(text: string): ServerMessage | null {
  let value: unknown
  try {
    value = JSON.parse(text)
  } catch {
    return null
  }
  if (kindOf(value) !== "object" || value === null) return null
  const record = value as Record<string, unknown>
  const fields = SERVER_FIELDS[record.t as ServerMessage["t"]]
  if (!fields) return null
  const ok = Object.entries(fields).every(
    ([name, kind]) => kindOf(record[name]) === kind
  )
  return ok ? (record as unknown as ServerMessage) : null
}

export interface OutputFrame {
  kind: number
  tab: number
  content: Uint8Array
}

/** `[type][terminal id, 8 bytes big endian][content]`. */
export function parseOutputFrame(data: ArrayBuffer): OutputFrame | null {
  if (data.byteLength < 9) return null
  const view = new DataView(data)
  return {
    kind: view.getUint8(0),
    tab: Number(view.getBigUint64(1)),
    content: new Uint8Array(data, 9)
  }
}

export interface PairTarget {
  host: string
  code: string
}

/** A `#pair=host:port/code` fragment, or a whole link holding one. */
export function parsePairLink(text: string): PairTarget | null {
  const match = /#pair=([A-Za-z0-9.-]+:\d{1,5})\/([0-9A-Za-z-]+)$/.exec(
    text.trim()
  )
  return match ? { host: match[1], code: match[2] } : null
}
