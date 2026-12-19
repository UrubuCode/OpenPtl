/**
 * Byte handling shared by the channel and the pairing.
 *
 * Small and separate because every one of these is a place where a silent
 * mistake produces a handshake that fails with no useful message: the two
 * sides simply stop agreeing, and there is nothing in either log that says
 * which byte moved.
 */

const encoder = new TextEncoder();

/**
 * Our byte arrays are always backed by a plain `ArrayBuffer`.
 *
 * TypeScript made `Uint8Array` generic over its buffer, and the Web Crypto
 * signatures refuse a `SharedArrayBuffer`-backed one. Naming the type once
 * keeps that detail out of every function below.
 */
export type Bytes = Uint8Array<ArrayBuffer>;

export const toBase64 = (bytes: Bytes): string =>
  btoa(String.fromCharCode(...bytes));

export const fromBase64 = (value: string): Bytes =>
  Uint8Array.from(atob(value), (char) => char.charCodeAt(0));

export function join(...parts: Bytes[]): Bytes {
  const total = parts.reduce((size, part) => size + part.length, 0);
  const out = new Uint8Array(total);
  let at = 0;
  for (const part of parts) {
    out.set(part, at);
    at += part.length;
  }
  return out;
}

/**
 * `SHA-256(label || parts)`.
 *
 * The label is inside the hash, not beside it: it is what keeps a digest
 * made for the channel from being accepted as one made for the pairing.
 */
export async function digest(label: string, ...parts: Bytes[]): Promise<Bytes> {
  const input = join(encoder.encode(label), ...parts);
  return new Uint8Array(await crypto.subtle.digest("SHA-256", input)) as Bytes;
}

export const utf8 = (value: string): Bytes => encoder.encode(value) as Bytes;
