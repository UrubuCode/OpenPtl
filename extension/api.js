// Único ponto que conhece a API do navegador e o programa de ponte.

export const api = globalThis.browser ?? globalThis.chrome;

const HOST = "app.openptl.host";
const VERSION = 1;

/** Manda um pedido ao OpenPtl e devolve os dados da resposta. */
export async function ask(tipo, campos = {}) {
  const id = crypto.randomUUID();
  const reply = await api.runtime.sendNativeMessage(HOST, { v: VERSION, id, tipo, ...campos });
  if (reply?.v !== VERSION || reply.id !== id) {
    throw new Error("Resposta inesperada do OpenPtl.");
  }
  if (reply.tipo === "erro") {
    throw new Error(`O OpenPtl recusou o pedido (${reply.dados?.codigo}).`);
  }
  return reply.dados;
}
