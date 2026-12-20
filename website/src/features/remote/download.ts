/**
 * Brings a file over, one piece per request: the computer's queue never
 * grows, and leaving stops it.
 */

export interface Piece {
  size: number
  data: Uint8Array
}

export class Transfers {
  private waiting = new Map<
    number,
    { done: (piece: Piece) => void; failed: (why: Error) => void }
  >()
  private ask: (path: string, offset: number) => number

  constructor(ask: (path: string, offset: number) => number) {
    this.ask = ask
  }

  /** The whole file, or `null` once `stopped` says so. */
  async fetch(
    path: string,
    progress: (got: number, size: number) => void,
    stopped: () => boolean
  ): Promise<Uint8Array<ArrayBuffer> | null> {
    let file: Uint8Array<ArrayBuffer> | null = null
    let got = 0
    for (;;) {
      if (stopped()) return null
      const piece = await this.piece(path, got)
      file ??= new Uint8Array(piece.size)
      // It grew or shrank while being read: what came is not the file.
      if (
        piece.size !== file.length ||
        (!piece.data.length && got < piece.size)
      )
        throw new Error("The file changed while it was read. Try again.")
      file.set(piece.data, got)
      got += piece.data.length
      progress(got, file.length)
      if (got >= file.length) return file
    }
  }

  private piece(path: string, offset: number): Promise<Piece> {
    return new Promise((done, failed) => {
      const seq = this.ask(path, offset)
      if (!seq) failed(new Error("Not connected."))
      else this.waiting.set(seq, { done, failed })
    })
  }

  chunk(seq: number, size: number, data: Uint8Array): void {
    this.waiting.get(seq)?.done({ size, data })
    this.waiting.delete(seq)
  }

  refused(seq: number, why: string): void {
    this.waiting.get(seq)?.failed(new Error(why))
    this.waiting.delete(seq)
  }

  /** The connection is new: nothing asked before will be answered. */
  drop(): void {
    for (const { failed } of this.waiting.values())
      failed(new Error("The connection was lost. Try again."))
    this.waiting.clear()
  }
}
