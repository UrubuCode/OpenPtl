/**
 * The channel's cryptography. Its pair is `src/libs/browser_channel.rs`:
 * labels, the ORDER of the four crossings and the counters have to match on
 * both sides, or the two simply stop understanding each other.
 */
import { digest, join, utf8, type Bytes } from "./bytes.ts";
import type { Identity } from "./identity.ts";

export const CURVE: EcKeyAlgorithm = { name: "ECDH", namedCurve: "P-256" };

export const CHANNEL_LABEL = "openptl/v1/channel";
// The two pairing labels that used to sit here went with the ceremony they
// belonged to: enrolment is a code made in the OpenPtl window and spent
// inside this channel, so there is no commitment to hash and no code to
// derive. `src/libs/browser_channel.rs` still defines them, for a build
// that meets an extension older than this one.

/** One ECDH crossing, raw. */
async function cross(secret: CryptoKey, raw: Bytes): Promise<Bytes> {
  const peer = await crypto.subtle.importKey("raw", raw, CURVE, false, []);
  const bits = await crypto.subtle.deriveBits({ name: "ECDH", public: peer }, secret, 256);
  return new Uint8Array(bits) as Bytes;
}

/**
 * The nonce for message number `counter`.
 *
 * Big-endian in the last eight of twelve bytes, with the first four left at
 * zero. It is a counter and not a random value because each direction has
 * its own key: a number used twice on one key would be the whole break, and
 * a counter makes "used twice" impossible rather than unlikely.
 */
export function nonce(counter: number): Bytes {
  const bytes = new Uint8Array(12) as Bytes;
  new DataView(bytes.buffer).setBigUint64(4, BigInt(counter));
  return bytes;
}

export interface Sealed {
  seal(plain: Bytes): Promise<Bytes>;
  open(sealed: Bytes): Promise<Bytes>;
}

/**
 * Derives the two directional keys from the four crossings.
 *
 * Four, and in this order: ephemeral-to-ephemeral, ephemeral-to-app,
 * mine-to-ephemeral, mine-to-app. The first gives forward secrecy, and the
 * ones that involve a permanent key are what bind the session to the two
 * identities — without them a stranger in the middle would negotiate a
 * perfectly good channel with each side.
 */
export async function sealedChannel(
  me: Identity,
  appRaw: Bytes,
  once: Identity,
  appOnce: Bytes,
): Promise<Sealed> {
  const secret = join(
    await cross(once.secret, appOnce),
    await cross(once.secret, appRaw),
    await cross(me.secret, appOnce),
    await cross(me.secret, appRaw),
  );
  const salt = await digest(CHANNEL_LABEL, me.raw, appRaw, once.raw, appOnce);
  const material = await crypto.subtle.importKey("raw", secret, "HKDF", false, ["deriveKey"]);

  const derive = (info: string, usage: KeyUsage) =>
    crypto.subtle.deriveKey(
      { name: "HKDF", hash: "SHA-256", salt, info: utf8(info) },
      material,
      { name: "AES-GCM", length: 256 },
      false,
      [usage],
    );

  const sealing = await derive("extension", "encrypt");
  const opening = await derive("application", "decrypt");
  let sent = 0;
  let received = 0;

  return {
    async seal(plain) {
      const iv = nonce(sent++);
      const out = await crypto.subtle.encrypt({ name: "AES-GCM", iv }, sealing, plain);
      return new Uint8Array(out) as Bytes;
    },
    async open(sealed) {
      const iv = nonce(received++);
      const out = await crypto.subtle.decrypt({ name: "AES-GCM", iv }, opening, sealed);
      return new Uint8Array(out) as Bytes;
    },
  };
}
