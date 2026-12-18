// Pedidos ao cofre, em termos da tela.

import { call } from "./link.js";

/** O cofre não pode responder agora; `estado` diz o que falta. */
export class NotReady extends Error {
  constructor(estado, dados = {}) {
    super(`OpenPtl: ${estado}`);
    this.estado = estado;
    this.dados = dados;
  }
}

function ready({ tipo, dados }) {
  if (tipo === "estado" && dados.estado !== "pronto") throw new NotReady(dados.estado, dados);
  // O app não reconheceu o canal: a identidade dele mudou. Só parear de novo.
  if (tipo === "erro") throw new NotReady("nao_pareado", dados);
  return { tipo, dados };
}

/** Passa se o cofre está aberto e esta extensão, pareada. */
export async function ensureReady() {
  ready(await call("estado"));
}

export async function listLogins(origem) {
  return ready(await call("listar", { origem })).dados;
}

export async function secretOf(origem, item) {
  const { tipo, dados } = ready(await call("segredo", { origem, item }));
  if (tipo !== "segredo") throw new Error("Este login não vale mais para este site.");
  return dados;
}

/** Devolve a mensagem de erro, ou nada se abriu. */
export async function unlock(senha) {
  const { tipo, dados } = await call("destrancar", { senha });
  if (tipo === "senha_errada") {
    return dados.restantes
      ? `Senha errada. Restam ${dados.restantes} tentativas.`
      : "Senha errada. Agora só dá para destrancar no OpenPtl.";
  }
  if (tipo === "tentativas_esgotadas") return "Muitas tentativas. Destranque no OpenPtl.";
  return "";
}

export async function unlockWithLedger() {
  const { tipo, dados } = await call("destrancar_ledger");
  return tipo === "ledger" ? dados.mensagem : "";
}
