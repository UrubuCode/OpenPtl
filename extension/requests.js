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

/** Recusa sobre um login só; a conversa com o cofre segue bem. */
export class Problem extends Error {}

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

/** Nomes, usuários e endereços do cofre inteiro. */
export async function listAll() {
  return ready(await call("listar_tudo")).dados;
}

export async function setFavorite(item, favorito) {
  ready(await call("favoritar", { item, favorito }));
}

const ASK_MS = 800;

/**
 * Senha e código de um login de outro site. Espera o usuário confirmar na
 * janela do OpenPtl; `asking` roda quando a pergunta aparece lá.
 */
export async function anySecret(item, asking) {
  for (let first = true; ; first = false) {
    const { tipo, dados } = ready(await call("revelar_outro", { item }));
    if (tipo === "segredo") return dados;
    if (tipo === "ocupado") throw new Problem("O OpenPtl já está pedindo outra confirmação.");
    if (tipo !== "aguardando_confirmacao") throw new Problem("Este login não existe mais no cofre.");
    if (first) asking();
    await new Promise((resolve) => setTimeout(resolve, ASK_MS));
  }
}

export async function secretOf(origem, item) {
  const { tipo, dados } = ready(await call("segredo", { origem, item }));
  if (tipo !== "segredo") throw new Problem("Este login não vale mais para este site.");
  return dados;
}

export async function codeOf(origem, item) {
  const { tipo, dados } = ready(await call("codigo", { origem, item }));
  if (tipo !== "codigo") throw new Problem("Este login não tem código 2FA.");
  return dados;
}

export async function oldPasswords(origem, item) {
  const { tipo, dados } = ready(await call("historico", { origem, item }));
  if (tipo !== "historico") throw new Problem("Este login não vale mais para este site.");
  return dados;
}

export async function editableLogin(origem, item) {
  const { tipo, dados } = ready(await call("editar", { origem, item }));
  if (tipo !== "edicao") throw new Problem("Este login não vale mais para este site.");
  return dados;
}

/** Devolve `{ id }`, ou `{ mensagem }` se algum campo foi recusado. */
export async function saveLogin(origem, login) {
  const { tipo, dados } = ready(await call("salvar", { origem, login }));
  if (tipo === "invalido") return { mensagem: dados.mensagem };
  if (tipo !== "salvo") throw new Problem("Este login não existe mais no cofre.");
  return { id: dados.item };
}

/** `{ resultado: "igual" | "novo" | "mudou", item, titulo }`. */
export async function compareLogin(origem, usuario, senha) {
  return ready(await call("conferir", { origem, usuario, senha })).dados;
}

export async function updatePassword(origem, item, senha) {
  const { tipo } = ready(await call("atualizar_senha", { origem, item, senha }));
  if (tipo !== "salvo") throw new Problem("Este login não existe mais no cofre.");
}

/**
 * Chaves de acesso. Devolve `{ tipo, dados }` como o aplicativo respondeu: quem
 * decide o que fazer é `passkeys.js`, na página.
 */
export async function passkey(tipo, campos) {
  return ready(await call(tipo, campos));
}

export async function deleteLogin(origem, item) {
  ready(await call("excluir", { origem, item }));
}

export async function lockVault() {
  await call("trancar");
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
