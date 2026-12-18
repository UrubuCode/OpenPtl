// Cópia de segredo com limpeza automática. Usado pelo popup e pelo fundo: o
// popup fecha antes do prazo, e quem limpa é o fundo, acordado por um alarme.

import { api } from "./api.js";

const ALARM = "limpar-area-de-transferencia";
const PENDING = "copiado";

async function digest(text, salt) {
  const bytes = new TextEncoder().encode(salt + text);
  return [...new Uint8Array(await crypto.subtle.digest("SHA-256", bytes))].join();
}

/** Copia e agenda a limpeza. `seconds` zero desliga. */
export async function copySecret(text, seconds) {
  await navigator.clipboard.writeText(text);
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

export async function matches(text, pending) {
  return (await digest(text, pending.salt)) === pending.hash;
}

/** Limpa só se ainda estiver lá o que copiamos: o usuário pode ter copiado outra coisa. */
async function clearIfOurs() {
  const { [PENDING]: pending } = await api.storage.session.get(PENDING);
  await api.storage.session.remove(PENDING);
  if (!pending) return;
  if (api.offscreen) {
    await api.offscreen.createDocument({
      url: "offscreen.html",
      reasons: ["CLIPBOARD"],
      justification: "Apagar a senha copiada depois do prazo.",
    });
    await api.runtime.sendMessage({ tipo: "limpar", pending });
    await api.offscreen.closeDocument();
  } else if (await matches(await navigator.clipboard.readText(), pending)) {
    await navigator.clipboard.writeText("");
  }
}

export function watchAlarms() {
  api.alarms.onAlarm.addListener((alarm) => {
    if (alarm.name === ALARM) clearIfOurs().catch(console.error);
  });
}
