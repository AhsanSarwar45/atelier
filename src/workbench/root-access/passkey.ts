import type { RootGrantAssertion } from '@/workbench/protocol';

/** Bytes from base64url, the encoding the root helper uses for challenges. */
export function fromBase64Url(value: string): ArrayBuffer {
  const plain = atob(value.replace(/-/g, '+').replace(/_/g, '/'));
  const bytes = new Uint8Array(plain.length);
  for (let i = 0; i < plain.length; i++) bytes[i] = plain.charCodeAt(i);
  return bytes.buffer;
}

export function toBase64Url(value: ArrayBuffer): string {
  let plain = '';
  for (const byte of new Uint8Array(value)) plain += String.fromCharCode(byte);
  return btoa(plain).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
}

/**
 * Browsers offer WebAuthn only in a secure context (HTTPS or localhost). On
 * plain HTTP `navigator.credentials` is undefined, so say why instead of
 * failing with a TypeError.
 */
function requirePasskeys(): void {
  if (typeof navigator === 'undefined' || !navigator.credentials) {
    throw new Error('Passkeys need HTTPS. Open Atelier over HTTPS, or approve on the computer.');
  }
}

/**
 * Sign a challenge with one of the user's passkeys. The browser asks for the
 * owner's fingerprint, face or PIN; the root helper checks the signature.
 */
export async function signChallenge(challenge: string): Promise<RootGrantAssertion> {
  requirePasskeys();
  const credential = await navigator.credentials.get({
    publicKey: {
      challenge: fromBase64Url(challenge),
      rpId: location.hostname,
      userVerification: 'required',
      timeout: 120_000,
    },
  }) as PublicKeyCredential | null;
  if (!credential) throw new Error('Passkey authentication was cancelled');
  const response = credential.response as AuthenticatorAssertionResponse;
  return {
    credentialId: toBase64Url(credential.rawId),
    authenticatorData: toBase64Url(response.authenticatorData),
    clientDataJSON: toBase64Url(response.clientDataJSON),
    signature: toBase64Url(response.signature),
  };
}

/**
 * Make a passkey for root access on this device. Returns what the root helper
 * keeps: the credential's id and its public key (SPKI), both base64url.
 */
export async function createPasskey(): Promise<{ credentialId: string; publicKey: string }> {
  requirePasskeys();
  const credential = await navigator.credentials.create({
    publicKey: {
      challenge: crypto.getRandomValues(new Uint8Array(32)),
      rp: { id: location.hostname, name: 'Atelier root access' },
      user: { id: crypto.getRandomValues(new Uint8Array(16)), name: 'atelier-root', displayName: 'Atelier root access' },
      pubKeyCredParams: [{ type: 'public-key', alg: -7 }],
      authenticatorSelection: { userVerification: 'required', residentKey: 'preferred' },
      timeout: 120_000,
    },
  }) as PublicKeyCredential | null;
  if (!credential) throw new Error('Passkey creation was cancelled');
  const response = credential.response as AuthenticatorAttestationResponse;
  const publicKey = response.getPublicKey?.();
  if (!publicKey) throw new Error('This browser cannot share the passkey\'s public key');
  return { credentialId: toBase64Url(credential.rawId), publicKey: toBase64Url(publicKey) };
}

/**
 * Whether the page was opened on the computer Atelier runs on. There the
 * system's password window is in front of the user, so it approves instead of
 * a passkey: a desktop browser often has no passkey store of its own, and a
 * password manager extension may take the prompt over.
 */
export function onTheComputer(hostname = typeof location === 'undefined' ? '' : location.hostname): boolean {
  return ['localhost', '127.0.0.1', '[::1]', '::1'].includes(hostname);
}
