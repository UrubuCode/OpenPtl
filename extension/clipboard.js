// Cópia de segredo com limpeza automática. Usado pelo popup e pelo fundo: o
// popup fecha antes do prazo, e quem limpa é o fundo, acordado por um alarme.

import { api } from "./api.js";

const ALARM = "limpar-area-de-transferencia";
const PENDING = "copiado";

async function digest(text, salt) {
  const bytes = new TextEncoder().encode(salt + text);
  return [...new Uint8Array(await crypto.subtle.digest("SHA-256", bytes))].join();
}

export async function matches(text, pending) {
  return (await digest(text, pending.salt)) === pending.hash;
}

// --- Chrome: o fundo não tem página, e sem página não há área de transferência.

let queue = Promise.resolve();

/** Só cabe uma página invisível por vez, então os pedidos fazem fila. */
function viaOffscreen(message) {
  const run = async () => {
    await api.offscreen.createDocument({
      url: "offscreen.html",
      reasons: ["CLIPBOARD"],
      justification: "Copiar um login e apagar a senha copiada depois do prazo.",
    });
    try {
      await api.runtime.sendMessage(message);
    } finally {
      await api.offscreen.closeDocument();
    }
  };
  queue = queue.then(run, run);
  return queue;
}

const hasPage = typeof document !== "undefined";

export function copyText(text) {
  return hasPage
    ? navigator.clipboard.writeText(text)
    : viaOffscreen({ tipo: "copiar", texto: text });
}

/** Copia e agenda a limpeza. `seconds` zero desliga. */
export async function copySecret(text, seconds) {
  await copyText(text);
  await api.alarms.clear(ALARM);
  if (!seconds) {
    await api.storage.session.remove(PENDING);
    return;
  }
  // Guarda só um resumo, em memória, para reconhecer o que foi copiado.
  const salt = crypto.randomUUID();
  await api.storage.session.set({ [PENDING]: { salt, hash: await digest(text, salt) } });
  await api.alarms.create(ALARM, { when: Date.now() + seconds * 1000 });
}

/** Limpa só se ainda estiver lá o que copiamos: o usuário pode ter copiado outra coisa. */
async function clearIfOurs() {
  const { [PENDING]: pending } = await api.storage.session.get(PENDING);
  await api.storage.session.remove(PENDING);
  if (!pending) return;
  if (!hasPage) {
    await viaOffscreen({ tipo: "limpar", pending });
  } else if (await matches(await navigator.clipboard.readText(), pending)) {
    await navigator.clipboard.writeText("");
  }
}

export function watchAlarms() {
  api.alarms.onAlarm.addListener((alarm) => {
    if (alarm.name === ALARM) clearIfOurs().catch(console.error);
  });
}
