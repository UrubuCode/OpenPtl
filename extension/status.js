// O que aparece enquanto o cofre não pode responder: app fechado, trancado, sem
// parear ou à espera do código.

import { finishPairing, pairingCode, startPairing } from "./link.js";
import { NotReady, unlock, unlockWithLedger } from "./requests.js";
import { $, icon } from "./ui.js";

/** Com a janela aberta, confere de novo se algo mudou no OpenPtl. */
const RETRY_MS = 2000;

const NOTICE = {
  app_fechado: ["app", "closed", "O OpenPtl está fechado", "Abra o aplicativo neste computador para usar os seus logins."],
  trancado: ["lock", "locked", "O cofre está trancado", "Destranque por aqui ou na janela do OpenPtl."],
  trancado_sem_par: ["lock", "locked", "O cofre está trancado", "Na primeira vez, conecte esta extensão. Em seguida você digita a senha mestre aqui mesmo."],
  nao_pareado: ["app", "empty", "Conecte ao OpenPtl", "Só depois de você confirmar no aplicativo esta extensão vê os seus logins."],
  aguardando: ["key", "empty", "Digite este código no OpenPtl", "A janela do aplicativo está pedindo. Se fechar aqui, o código continua valendo."],
};
const STATE = {
  app_fechado: ["closed", "Fechado"],
  trancado: ["locked", "Trancado"],
  trancado_sem_par: ["locked", "Trancado"],
  nao_pareado: ["closed", "Não conectado"],
  aguardando: ["locked", "Aguardando"],
  aberto: ["open", "Aberto"],
  sem_site: ["open", "Aberto"],
  erro: ["closed", "Sem conexão"],
};

export function showState(name) {
  clearTimeout(retry);
  if (name === "aberto" || name === "sem_site") shown = "";
  const [kind, label] = STATE[name];
  $("state").dataset.kind = kind;
  $("state").textContent = label;
  $("state").hidden = false;
  $("app-state").textContent = label;
  // O CSS mostra "novo" e "trancar" só com o cofre aberto.
  document.body.dataset.vault = name;
}

let forget = () => {};

/** `extra` é a parte da tela que acompanha o aviso: conectar, código ou senha. */
export function showNotice([name, kind, title, text], extra) {
  const notice = $("notice");
  icon(notice, name);
  notice.dataset.kind = kind;
  notice.querySelector("h2").textContent = title;
  notice.querySelector("p").textContent = text;
  for (const part of ["connect", "code", "unlock"]) $(part).hidden = part !== extra;
  notice.hidden = false;
  // Trancou com um login aberto na tela: sai dela e apaga o que mostrava.
  if (!$("back").hidden) $("back").click();
  forget();
  $("count").hidden = true;
}

let retry;
let shown = "";

/** Espera o usuário agir no OpenPtl, sem refazer a tela em que ele digita. */
async function wait(error, again) {
  let { estado } = error;
  const code = await pairingCode();
  if (estado === "trancado" && !("ledger" in error.dados)) estado = "trancado_sem_par";
  if (estado === "aguardando" && !code) estado = "nao_pareado";

  if (shown !== estado + code) {
    showState(estado);
    shown = estado + code;
    const extra = { nao_pareado: "connect", trancado_sem_par: "connect", aguardando: "code", trancado: "unlock" }[estado];
    showNotice(NOTICE[estado], extra);
    if (extra === "code") $("code").textContent = `${code.slice(0, 3)} ${code.slice(3)}`;
    if (extra === "unlock") {
      $("unlock-ledger").hidden = !error.dados.ledger;
      $("unlock-error").textContent = "";
      $("master").focus();
    }
  }
  clearTimeout(retry);
  retry = setTimeout(again, RETRY_MS);
}

/** Mostra por que o cofre não respondeu e tenta de novo com `again`. */
export function waitForApp(error, again) {
  clearTimeout(retry);
  if (error instanceof NotReady && NOTICE[error.estado]) {
    wait(error, again).catch(console.error);
    return;
  }
  console.error(error);
  showState("erro");
  shown = "";
  showNotice(["warning", "error", "Não consegui falar com o OpenPtl", error.message]);
}

/** `onForget` apaga da tela o que veio do cofre. */
export function setForget(onForget) {
  forget = onForget;
}

export function bindStatus(guard, again) {
  const tryUnlock = async (action) => {
    clearTimeout(retry);
    const controls = $("unlock").querySelectorAll("input, button");
    for (const control of controls) control.disabled = true;
    try {
      const problem = await action();
      $("unlock-error").textContent = problem;
      if (!problem) shown = "";
    } catch (error) {
      $("unlock-error").textContent = error.message;
    }
    for (const control of controls) control.disabled = false;
    again();
  };

  $("connect").addEventListener(
    "click",
    guard(async () => {
      await finishPairing();
      const { dados } = await startPairing();
      throw new NotReady(dados.estado ?? "nao_pareado", dados);
    }),
  );
  $("unlock").addEventListener("submit", (event) => {
    event.preventDefault();
    const senha = $("master").value;
    // Sai do campo antes de qualquer outra coisa.
    $("master").value = "";
    if (senha) tryUnlock(() => unlock(senha));
  });
  $("unlock-ledger").addEventListener("click", () => {
    $("unlock-error").textContent = "Confirme no Ledger.";
    tryUnlock(unlockWithLedger);
  });
}
