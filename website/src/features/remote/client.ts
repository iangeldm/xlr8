/**
 * The connection to the computer: authentication, state and reconnection.
 * It never re-sends what the user typed.
 */
import {
  type ClientMessage,
  type Command,
  type OutputFrame,
  type Permission,
  type ServerMessage,
  negotiate,
  parseOutputFrame,
  parseServerMessage
} from "./protocol"
import { type Identity, newKeyPair, saveIdentity, sign } from "./store"

export type ConnectionState =
  | "connecting"
  | "approval"
  | "locked"
  | "connected"
  | "reconnecting"
  | "unreachable"
  | "replaced"
  | "disconnected"
  | "revoked"
  | "denied"
  | "incompatible"

/** Seconds between attempts. */
const BACKOFF = [1, 2, 5, 10]
/** A socket still opening after this is given up and tried again. */
const OPEN_WITHIN_MS = 10_000
/** Away for longer than this, the socket is not trusted on return. */
const AWAY_MS = 3_000

export interface Assertion {
  authenticator_data: string
  client_data: string
  signature: string
}

export interface ClientEvents {
  state(state: ConnectionState, detail: string): void
  message(message: ServerMessage): void
  output(frame: OutputFrame): void
  /** Answers the lock; `null` if the user did not. */
  unlock(challenge: string, credentialId: string): Promise<Assertion | null>
}

export interface PairRequest {
  host: string
  code: string
  name: string
}

export class Client {
  permission: Permission = "read_only"
  /** The version spoken with the computer. */
  protocol = 1
  private socket: WebSocket | null = null
  private identity: Identity | null
  private pairing: PairRequest | null = null
  private pairingKey: CryptoKey | null = null
  private events: ClientEvents
  private nonce = ""
  private seq = 0
  private attempts = 0
  private timer = 0
  private opening = 0
  private hiddenAt = 0
  /** No more automatic attempts: replaced, revoked, forgotten. */
  private stopped = false

  constructor(events: ClientEvents, identity: Identity | null) {
    this.events = events
    this.identity = identity
    document.addEventListener("visibilitychange", () => {
      if (document.visibilityState === "visible") this.wake()
      else this.hiddenAt = Date.now()
    })
    // The network came back (Wi-Fi to mobile data, the VPN waking up).
    window.addEventListener("online", () => this.wake(true))
  }

  get paired(): Identity | null {
    return this.identity
  }

  connect(): void {
    if (!this.identity && !this.pairing) return
    this.stopped = false
    this.open()
  }

  pair(request: PairRequest): void {
    this.pairing = request
    this.attempts = 0
    this.connect()
  }

  close(): void {
    this.stopped = true
    this.drop()
  }

  forget(): void {
    this.close()
    this.identity = null
    this.pairing = null
  }

  /** The message's `seq`, or `0` when nothing was sent. */
  send(command: Command): number {
    if (this.socket?.readyState !== WebSocket.OPEN) return 0
    this.seq += 1
    this.write({ ...command, seq: this.seq })
    return this.seq
  }

  private write(message: ClientMessage): void {
    this.socket?.send(JSON.stringify(message))
  }

  private drop(): void {
    window.clearTimeout(this.timer)
    window.clearTimeout(this.opening)
    const socket = this.socket
    this.socket = null
    socket?.close()
  }

  /**
   * Back in the foreground: try at once. A phone that slept keeps a socket
   * that reads as open while the computer dropped it long ago, so after being
   * away (or a network change) it is replaced.
   */
  private wake(changed = false): void {
    if (document.visibilityState !== "visible" || this.stopped) return
    const away = this.hiddenAt > 0 && Date.now() - this.hiddenAt > AWAY_MS
    this.hiddenAt = 0
    const alive = this.socket && this.socket.readyState <= WebSocket.OPEN
    if (alive && !away && !changed) return
    this.attempts = 0
    this.connect()
  }

  private open(): void {
    this.drop()
    const host = this.pairing?.host ?? this.identity?.host
    if (!host) return
    this.events.state("connecting", host)
    let socket: WebSocket
    try {
      socket = new WebSocket(`wss://${host}/`)
    } catch {
      this.events.state("unreachable", host)
      return
    }
    socket.binaryType = "arraybuffer"
    this.socket = socket
    this.opening = window.setTimeout(() => {
      if (socket !== this.socket) return
      this.drop()
      this.retry()
    }, OPEN_WITHIN_MS)
    socket.onopen = () => window.clearTimeout(this.opening)
    socket.onmessage = (event) => {
      if (socket !== this.socket) return
      if (typeof event.data === "string") void this.receive(event.data)
      else {
        const frame = parseOutputFrame(event.data as ArrayBuffer)
        if (frame) this.events.output(frame)
      }
    }
    socket.onclose = () => {
      if (socket !== this.socket) return
      window.clearTimeout(this.opening)
      this.socket = null
      this.retry()
    }
  }

  private retry(): void {
    if (this.stopped) return
    // A pairing code is single use: no second attempt with it.
    if (this.pairing) {
      this.pairing = null
      this.stopped = true
      this.events.state("unreachable", "Could not pair. Ask for a new code.")
      return
    }
    const host = this.identity?.host ?? ""
    const state = this.attempts < 2 ? "reconnecting" : "unreachable"
    this.events.state(state, host)
    // Only while visible; `wake` covers the rest.
    if (document.visibilityState !== "visible") return
    const wait = BACKOFF[Math.min(this.attempts, BACKOFF.length - 1)]
    this.attempts += 1
    this.timer = window.setTimeout(() => this.open(), wait * 1000)
  }

  private stop(state: ConnectionState, detail: string): void {
    this.stopped = true
    this.pairing = null
    this.drop()
    this.events.state(state, detail)
  }

  private async receive(text: string): Promise<void> {
    const message = parseServerMessage(text)
    if (!message) return
    switch (message.t) {
      case "challenge": {
        const version = negotiate(message.protocol)
        if (version === null) {
          this.stop("incompatible", "Reload this app to update it.")
          return
        }
        this.protocol = version
        this.nonce = message.nonce
        await this.authenticate()
        break
      }
      case "pair_result":
        await this.paired_(message.ok, message.device_id, message.error)
        break
      case "unlock": {
        this.events.state("locked", "")
        const answer = await this.events.unlock(
          message.challenge,
          message.credential_id
        )
        if (answer) this.write({ t: "unlock", ...answer })
        else this.stop("disconnected", "Unlock was cancelled.")
        break
      }
      case "ready":
        this.permission = message.permission
        this.attempts = 0
        if (this.identity?.renamed) {
          this.identity = { ...this.identity, renamed: false }
          void saveIdentity(this.identity)
        }
        this.events.state("connected", message.pc)
        this.events.message(message)
        break
      case "closed":
        if (message.reason === "replaced")
          this.stop("replaced", "Another device connected.")
        else if (message.reason === "revoked")
          this.stop("revoked", "The computer removed this device.")
        else if (message.reason === "disconnected")
          this.stop("disconnected", "The computer disconnected this device.")
        break
      case "error":
        if (message.code === "revoked")
          this.stop("revoked", "This device is not paired any more.")
        else if (message.code.startsWith("update_"))
          this.stop("incompatible", message.message)
        else if (message.code === "blocked" || message.code === "unlock_failed")
          this.stop("disconnected", message.message)
        else this.events.message(message)
        break
      default:
        this.events.message(message)
    }
  }

  private async authenticate(): Promise<void> {
    if (this.pairing) {
      const { privateKey, publicKey } = await newKeyPair()
      this.pairingKey = privateKey
      this.events.state("approval", "Allow this device on the computer.")
      this.write({
        t: "pair",
        protocol: this.protocol,
        code: this.pairing.code,
        name: this.pairing.name,
        public_key: publicKey
      })
      return
    }
    const identity = this.identity
    if (!identity) return
    const signature = await sign(
      identity.privateKey,
      `xlr8-remote-v1|auth|${identity.host}|${this.nonce}|${identity.deviceId}`
    )
    this.write({
      t: "auth",
      protocol: this.protocol,
      device_id: identity.deviceId,
      signature,
      ...(identity.renamed ? { name: identity.name } : {})
    })
  }

  private async paired_(
    ok: boolean,
    deviceId: string | null,
    error: string | null
  ): Promise<void> {
    const request = this.pairing
    if (!request || !this.pairingKey) return
    if (!ok || !deviceId) {
      this.stop(
        "denied",
        error === "bad_code"
          ? "Wrong or expired code."
          : error === "too_many_devices"
            ? "The computer has too many devices. Revoke one first."
            : "The computer did not allow this device."
      )
      return
    }
    this.identity = {
      host: request.host,
      deviceId,
      privateKey: this.pairingKey,
      name: request.name
    }
    this.pairing = null
    await saveIdentity(this.identity)
    await this.authenticate()
  }
}
