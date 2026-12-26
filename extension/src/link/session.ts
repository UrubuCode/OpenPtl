/**
 * One conversation with OpenPtl: greet, then exchange sealed messages.
 *
 * # Why the channel is encrypted between two local processes
 *
 * The native bridge in the middle only relays, and its manifest sits in a
 * directory any program of this user can write. So it is not trusted with
 * content: it sees sealed frames and the length of them. The four crossings
 * are mirrored in `src/libs/browser_channel.rs` — the labels, the ORDER and
 * the counters have to stay in step, and a change on one side without the
 * other produces a handshake that fails with nothing useful in either log.
 *
 * # What the greeting proves
 *
 * Possession of the private half of this extension's permanent key: only a
 * holder derives the same channel key. That is continuity, not identity —
 * "the same party you enrolled" — and it is the most the operating system
 * allows, because the process on the other end of a local pipe can be any
 * program of this user. Which is exactly why opening a server is still
 * confirmed in the OpenPtl window.
 */
import { fromBase64, toBase64, utf8 } from "./bytes.ts";
import { sealedChannel, type Sealed } from "./crypto.ts";
import { identity, newPair } from "./identity.ts";
import { withPort, type Port, type Reply } from "./port.ts";

const decoder = new TextDecoder();

/** An open conversation. Valid until the port closes. */
export interface Session {
  /** Sends one sealed message and returns what came back. */
  exchange(message: Record<string, unknown>): Promise<Reply>;
}

/**
 * The application's public key, learned from the plain state message.
 *
 * Public by definition and useless on its own: it lets a program derive a
 * channel, and `apps.bin` decides whether that channel is served. See the
 * comment on `Message::State` in `src/backend/browser/requests.rs`.
 */
async function applicationKey(port: Port): Promise<string | null> {
  const reply = await port.send({ kind: "state" });
  if (reply.kind !== "state") return null;
  const key = reply.data?.["key"];
  return typeof key === "string" && key.length > 0 ? key : null;
}

async function greet(port: Port, appKey: string): Promise<Session | null> {
  const me = await identity();
  const once = await newPair();

  const hello = await port.send({
    kind: "hello",
    key: toBase64(me.raw),
    ephemeral: toBase64(once.raw),
  });
  if (hello.kind !== "hello") return null;

  const appOnce = fromBase64(String(hello.data?.["ephemeral"] ?? ""));
  const sealed: Sealed = await sealedChannel(me, fromBase64(appKey), once, appOnce);
  return { exchange: (message) => unseal(port, sealed, message) };
}

async function unseal(
  port: Port,
  sealed: Sealed,
  message: Record<string, unknown>,
): Promise<Reply> {
  const payload = await sealed.seal(utf8(JSON.stringify(message)));
  const reply = await port.send({ kind: "sealed", data: toBase64(payload) });
  // An unsealed answer to a sealed request is OpenPtl saying it could not
  // open the channel at all. Passed up as it is: decoding it as a sealed
  // frame would turn a clear refusal into a decryption error.
  if (reply.kind !== "sealed") return reply;
  const opened = await sealed.open(fromBase64(String(reply["data"] ?? "")));
  return JSON.parse(decoder.decode(opened)) as Reply;
}

/**
 * Opens a conversation, runs `action`, and closes the port even on a throw.
 *
 * A port per conversation rather than one kept open: a service worker is
 * stopped whenever the browser feels like it, and a long-lived port is a
 * thing to resurrect on every wake-up. Opening costs a pipe connect and
 * one round trip, and it means there is no state to get out of step.
 */
export async function withSession<T>(
  action: (session: Session) => Promise<T>,
  onUnavailable: () => T,
): Promise<T> {
  return withPort(async (port) => {
    const appKey = await applicationKey(port);
    if (!appKey) return onUnavailable();
    const session = await greet(port, appKey);
    return session ? action(session) : onUnavailable();
  });
}
