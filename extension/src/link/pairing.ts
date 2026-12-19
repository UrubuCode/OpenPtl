/**
 * Pairing: how the application learns this extension's key, and how the
 * person checks that it learned the right one.
 *
 * The shape is commit-then-reveal, and the order is the whole point. The
 * extension sends a HASH of its key first; only after the application has
 * answered with its own key and challenge does the extension reveal the
 * key itself. Neither side can pick the six digits that come out, because
 * each has committed before seeing the other's contribution.
 *
 * That six-digit number is the only thing a person can actually verify. It
 * appears in the extension and is typed into the application window, so a
 * program that is not this extension has nowhere to display it.
 */
import { digest, fromBase64, toBase64 } from "./bytes.ts";
import { CODE_LABEL, COMMIT_LABEL } from "./crypto.ts";
import { identity } from "./identity.ts";
import { withPort, type Reply } from "./port.ts";
import { APP_KEY } from "./channel.ts";
import { api, sessionStore } from "../browser.ts";

const CODE = "codigo_de_pareamento";

/**
 * What to call this browser in the application's window.
 *
 * A label for the person to recognize the right row, never an identity:
 * a user agent is self-declared and so is this.
 */
function browserName(): string {
  const agent = navigator.userAgent;
  if ("brave" in navigator) return "Brave";
  if (agent.includes("Edg/")) return "Edge";
  if (agent.includes("Firefox/")) return "Firefox";
  return "Chrome";
}

/** Starts pairing. The code is kept so a reopened popup can show it again. */
export async function startPairing(): Promise<Reply> {
  const me = await identity();
  const salt = crypto.getRandomValues(new Uint8Array(32));

  return withPort(async (port) => {
    const offer = await port.send({
      tipo: "parear",
      compromisso: toBase64(await digest(COMMIT_LABEL, me.raw, salt)),
      navegador: browserName(),
    });
    if (offer.tipo !== "parear") return offer;

    const reply = await port.send({
      tipo: "revelar",
      chave: toBase64(me.raw),
      sal: toBase64(salt),
    });
    if (reply.tipo !== "estado") return reply;

    const app = fromBase64(String(offer.dados?.["chave"] ?? ""));
    const challenge = fromBase64(String(offer.dados?.["desafio"] ?? ""));
    const hash = await digest(CODE_LABEL, me.raw, salt, app, challenge);
    const number = new DataView(hash.buffer).getBigUint64(0) % 1000000n;

    await api.storage.local.set({ [APP_KEY]: offer.dados?.["chave"] });
    await sessionStore().set({ [CODE]: String(number).padStart(6, "0") });
    return reply;
  });
}

/** The code to show, while pairing is in progress. */
export async function pairingCode(): Promise<string | undefined> {
  const stored = await sessionStore().get(CODE);
  return stored[CODE] as string | undefined;
}

export async function finishPairing(): Promise<void> {
  await sessionStore().remove(CODE);
}
