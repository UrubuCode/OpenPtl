// Único ponto que conhece a API do navegador e o programa de ponte.

export const api = globalThis.browser ?? globalThis.chrome;

const HOST = "app.openptl.host";
const VERSION = 1;

/** O OpenPtl está fechado ou trancado: só resta esperar o usuário agir lá. */
export class NotReady extends Error {
  constructor(estado) {
    super(`OpenPtl: ${estado}`);
    this.estado = estado;
  }
}

/** Manda um pedido ao OpenPtl e devolve os dados da resposta. */
export async function ask(tipo, campos = {}) {
  const id = crypto.randomUUID();
  const reply = await api.runtime.sendNativeMessage(HOST, { v: VERSION, id, tipo, ...campos });
  if (reply?.v !== VERSION || reply.id !== id) {
    throw new Error("Resposta inesperada do OpenPtl.");
  }
  // Fechado ou trancado é a resposta a qualquer pedido, não só a `estado`.
  if (reply.tipo === "estado" && ["app_fechado", "trancado"].includes(reply.dados.estado)) {
    throw new NotReady(reply.dados.estado);
  }
  if (reply.tipo === "erro") {
    throw new Error(`O OpenPtl recusou o pedido (${reply.dados?.codigo}).`);
  }
  return reply.dados;
}
