/**
 * The optional lock (Face ID, fingerprint or PIN) with WebAuthn. The
 * computer holds the public key and checks every unlock itself.
 */
import type { Assertion } from "./client"
import { fromBase64, toBase64 } from "./store"

/** COSE algorithm: ECDSA P-256 with SHA-256. */
const ES256 = -7

/** Why this device cannot lock, or `null` when it can. */
export async function unsupported(): Promise<string | null> {
  const api = window.PublicKeyCredential
  if (!api) return "This browser has no WebAuthn."
  const platform = await api.isUserVerifyingPlatformAuthenticatorAvailable()
  return platform ? null : "No Face ID, fingerprint or PIN on this device."
}

function random(): Uint8Array<ArrayBuffer> {
  return crypto.getRandomValues(new Uint8Array(32))
}

/** Creates the lock's credential; `null` if the user did not finish. */
export async function register(
  name: string
): Promise<{ id: string; public_key: string } | null> {
  const credential = (await navigator.credentials.create({
    publicKey: {
      rp: { name: "xlr8 Remote" },
      user: { id: random(), name, displayName: name },
      challenge: random(),
      pubKeyCredParams: [{ type: "public-key", alg: ES256 }],
      authenticatorSelection: {
        authenticatorAttachment: "platform",
        userVerification: "required",
        residentKey: "discouraged"
      },
      timeout: 60_000
    }
  })) as PublicKeyCredential | null
  if (!credential) return null
  const response = credential.response as AuthenticatorAttestationResponse
  const spki = response.getPublicKey()
  if (response.getPublicKeyAlgorithm() !== ES256 || !spki) return null
  // SubjectPublicKeyInfo ends with the uncompressed point.
  return {
    id: toBase64(credential.rawId),
    public_key: toBase64(new Uint8Array(spki).slice(-65))
  }
}

export async function unlock(
  challenge: string,
  credentialId: string
): Promise<Assertion | null> {
  const credential = (await navigator.credentials.get({
    publicKey: {
      challenge: fromBase64(challenge),
      allowCredentials: [{ type: "public-key", id: fromBase64(credentialId) }],
      userVerification: "required",
      timeout: 55_000
    }
  })) as PublicKeyCredential | null
  if (!credential) return null
  const response = credential.response as AuthenticatorAssertionResponse
  return {
    authenticator_data: toBase64(response.authenticatorData),
    client_data: toBase64(response.clientDataJSON),
    signature: toBase64(response.signature)
  }
}
