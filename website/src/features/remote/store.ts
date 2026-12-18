/**
 * What the app keeps on the phone: the computer it is paired with and its
 * key. The private key is a non-extractable `CryptoKey`, which only
 * IndexedDB can hold.
 */

export interface Identity {
  /** `name:port` of the computer in the tailnet. */
  host: string
  deviceId: string
  privateKey: CryptoKey
  /** The device name as the user wrote it. */
  name: string
  /** The WebAuthn credential of the lock, when on. */
  credentialId?: string
  /** The name changed here and the computer does not know yet. */
  renamed?: boolean
}

const DB = "xlr8-remote"
const STORE = "identity"
const KEY = "computer"

function open(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const request = indexedDB.open(DB, 1)
    request.onupgradeneeded = () => request.result.createObjectStore(STORE)
    request.onsuccess = () => resolve(request.result)
    request.onerror = () => reject(request.error)
  })
}

async function run<T>(
  mode: IDBTransactionMode,
  op: (store: IDBObjectStore) => IDBRequest<T>
): Promise<T> {
  const db = await open()
  try {
    return await new Promise<T>((resolve, reject) => {
      const transaction = db.transaction(STORE, mode)
      const request = op(transaction.objectStore(STORE))
      transaction.oncomplete = () => resolve(request.result)
      transaction.onerror = () => reject(transaction.error)
    })
  } finally {
    db.close()
  }
}

export async function loadIdentity(): Promise<Identity | null> {
  const found = await run<Identity | undefined>("readonly", (s) => s.get(KEY))
  return found ?? null
}

export async function saveIdentity(identity: Identity): Promise<void> {
  await run("readwrite", (s) => s.put(identity, KEY))
}

export async function forgetIdentity(): Promise<void> {
  await run("readwrite", (s) => s.delete(KEY))
}

export function toBase64(data: ArrayBuffer | Uint8Array): string {
  const bytes = data instanceof Uint8Array ? data : new Uint8Array(data)
  return btoa(String.fromCharCode(...bytes))
}

export function fromBase64(text: string): Uint8Array<ArrayBuffer> {
  const binary = atob(text.replaceAll("-", "+").replaceAll("_", "/"))
  const bytes = new Uint8Array(binary.length)
  for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i)
  return bytes
}

/** A device key pair; the private half never leaves this browser. */
export async function newKeyPair(): Promise<{
  privateKey: CryptoKey
  publicKey: string
}> {
  const pair = await crypto.subtle.generateKey(
    { name: "ECDSA", namedCurve: "P-256" },
    false,
    ["sign", "verify"]
  )
  const raw = await crypto.subtle.exportKey("raw", pair.publicKey)
  return { privateKey: pair.privateKey, publicKey: toBase64(raw) }
}

export async function sign(key: CryptoKey, text: string): Promise<string> {
  const signature = await crypto.subtle.sign(
    { name: "ECDSA", hash: "SHA-256" },
    key,
    new TextEncoder().encode(text)
  )
  return toBase64(signature)
}
