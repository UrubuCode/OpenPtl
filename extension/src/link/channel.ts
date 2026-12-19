/**
 * Talking to the vault: greet, then exchange sealed requests.
 */
import { fromBase64, toBase64, utf8, type Bytes } from "./bytes.ts";
import { sealedChannel, type Sealed } from "./crypto.ts";
import { identity, newPair } from "./identity.ts";
import { withPort, type Port, type Reply } from "./port.ts";
import { api } from "../browser.ts";

export const APP_KEY = "chave_do_app";

const decoder = new TextDecoder();

interface Greeting {
  exchange?: (request: Record<string, unknown>) => Promise<Reply>;
  /** The application answered something other than a greeting. */
  refused?: Reply;
}

async function greet(port: Port, appRaw: Bytes): Promise<Greeting> {
  const me = await identity();
  const once = await newPair();

  const hello = await port.send({
    tipo: "ola",
    chave: toBase64(me.raw),
    efemera: toBase64(once.raw),
  });
  if (hello.tipo !== "ola") return { refused: hello };

  const appOnce = fromBase64(String(hello.dados?.["efemera"] ?? ""));
  const sealed: Sealed = await sealedChannel(me, appRaw, once, appOnce);

  const exchange = async (request: Record<string, unknown>): Promise<Reply> => {
    const payload = await sealed.seal(utf8(JSON.stringify(request)));
    const reply = await port.send({ tipo: "cifrado", dados: toBase64(payload) });
    // An unsealed answer to a sealed request is the application saying it
    // could not open the channel at all — pass it up as it is.
    if (reply.tipo !== "cifrado") return reply;
    const opened = await sealed.open(fromBase64(String(reply["dados"] ?? "")));
    return JSON.parse(decoder.decode(opened)) as Reply;
  };

  return { exchange };
}

/**
 * Sends one request and returns `{ tipo, dados }`.
 *
 * Before pairing there is no channel, so the only thing asked is the state,
 * in the clear. That answer carries no secret by design: it says whether
 * the vault is locked and whether this extension is known, which is what a
 * popup needs in order to show the right screen.
 */
export async function call(
  tipo: string,
  fields: Record<string, unknown> = {},
): Promise<Reply> {
  const stored = await api.storage.local.get(APP_KEY);
  const app = stored[APP_KEY] as string | undefined;

  return withPort(async (port) => {
    if (!app) return port.send({ tipo: "estado" });
    const { exchange, refused } = await greet(port, fromBase64(app));
    return refused ?? exchange!({ tipo, ...fields });
  });
}
