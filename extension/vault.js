import { api } from "./api.js";
import { openDetail } from "./detail.js";
import { fillLogin } from "./fill.js";
import { finishPairing, pairingCode, startPairing } from "./link.js";
import { ensureReady, listLogins, NotReady, secretOf, unlock, unlockWithLedger } from "./requests.js";
import { $, copyPassword, copyText, icon, toast } from "./ui.js";

/** Com o popup aberto, confere de novo se algo mudou no OpenPtl. */
const RETRY_MS = 2000;

const NOTICE = {
  app_fechado: ["app", "closed", "O OpenPtl está fechado", "Abra o aplicativo neste computador para usar os seus logins."],
  trancado: ["lock", "locked", "O cofre está trancado", "Destranque por aqui ou na janela do OpenPtl."],
  trancado_sem_par: ["lock", "locked", "O cofre está trancado", "Destranque na janela do OpenPtl para conectar esta extensão."],
  nao_pareado: ["app", "empty", "Conecte ao OpenPtl", "Só depois de você confirmar no aplicativo esta extensão vê os seus logins."],
  aguardando: ["key", "empty", "Digite este código no OpenPtl", "A janela do aplicativo está pedindo. Se fechar aqui, o código continua valendo."],
  sem_login: ["key", "empty", "Nenhum login para este site", ""],
  sem_site: ["app", "empty", "Nada para preencher aqui", "Abra a página de login de um site e clique de novo no OpenPtl."],
};
const STATE = {
  app_fechado: ["closed", "Fechado"],
  trancado: ["locked", "Trancado"],
  trancado_sem_par: ["locked", "Trancado"],
  nao_pareado: ["closed", "Não conectado"],
  aguardando: ["locked", "Aguardando"],
  aberto: ["open", "Aberto"],
  erro: ["closed", "Sem conexão"],
};
const RESULT = {
  preenchido: ["Preenchido. Confira e entre."],
  so_senha: ["Preenchi só a senha: não achei o campo de usuário.", true],
  sem_campo_de_senha: ["Não achei um campo de senha nesta página.", true],
  origem_mudou: ["A página mudou de endereço. Nada foi preenchido.", true],
};

function showState(name) {
  const [kind, label] = STATE[name];
  $("state").dataset.kind = kind;
  $("state").textContent = label;
  $("state").hidden = false;
  $("app-state").textContent = label;
}

/** `extra` é a parte da tela que acompanha o aviso: conectar, código ou senha. */
function showNotice([name, kind, title, text], extra) {
  const notice = $("notice");
  icon(notice, name);
  notice.dataset.kind = kind;
  notice.querySelector("h2").textContent = title;
  notice.querySelector("p").textContent = text;
  for (const part of ["connect", "code", "unlock"]) $(part).hidden = part !== extra;
  notice.hidden = false;
  $("suggestions").hidden = true;
  $("logins").replaceChildren();
  // Trancou com um login aberto na tela: sai dela e apaga o que mostrava.
  if (!$("detail").hidden) $("back").click();
  $("count").hidden = true;
}

let retry;
let shown = "";

/** Espera o usuário agir no OpenPtl, sem refazer a tela em que ele digita. */
async function wait(error) {
  let { estado } = error;
  const code = await pairingCode();
  if (estado === "trancado" && !("ledger" in error.dados)) estado = "trancado_sem_par";
  if (estado === "aguardando" && !code) estado = "nao_pareado";

  if (shown !== estado + code) {
    shown = estado + code;
    showState(estado);
    const extra = { nao_pareado: "connect", aguardando: "code", trancado: "unlock" }[estado];
    showNotice(NOTICE[estado], extra);
    if (extra === "code") $("code").textContent = `${code.slice(0, 3)} ${code.slice(3)}`;
    if (extra === "unlock") {
      $("unlock-ledger").hidden = !error.dados.ledger;
      $("unlock-error").textContent = "";
      $("master").focus();
    }
  }
  retry = setTimeout(startVault, RETRY_MS);
}

function showError(error) {
  clearTimeout(retry);
  if (error instanceof NotReady && NOTICE[error.estado]) {
    wait(error).catch(console.error);
    return;
  }
  console.error(error);
  shown = "";
  showState("erro");
  showNotice(["warning", "error", "Não consegui falar com o OpenPtl", error.message]);
}

async function activeTab() {
  const [tab] = await api.tabs.query({ active: true, currentWindow: true });
  return tab;
}

function originOf(tab) {
  const url = URL.parse(tab?.url ?? "");
  return url && ["http:", "https:"].includes(url.protocol) ? url.origin : null;
}

async function fill(tabId, origin, item) {
  const secret = await secretOf(origin, item);
  const tab = await activeTab();
  if (tab.id !== tabId || originOf(tab) !== origin) return "origem_mudou";
  // Sem `allFrames`: só o quadro principal.
  const [outcome] = await api.scripting.executeScript({
    target: { tabId },
    func: fillLogin,
    args: [origin, secret.usuario, secret.senha],
  });
  return outcome?.result;
}

/** Um clique por vez, com o erro mostrado na tela. */
function guard(action) {
  return async (event) => {
    const button = event.currentTarget;
    button.disabled = true;
    try {
      await action();
    } catch (error) {
      showError(error);
    }
    button.disabled = false;
  };
}

/** Clicar na linha preenche; os ícones copiam e abrem os detalhes. */
function row(tabId, origin, login) {
  const root = $("login").content.cloneNode(true).firstElementChild;
  root.querySelector(".avatar").textContent = [...login.titulo][0]?.toUpperCase() ?? "?";
  root.querySelector("strong").textContent = login.titulo;
  root.querySelector("small").textContent = login.usuario;
  root.querySelector(".fill").setAttribute("aria-label", `Preencher ${login.titulo}, ${login.usuario}`);

  const fillPage = async () => {
    const outcome = await fill(tabId, origin, login.id);
    toast(...(RESULT[outcome] ?? ["Não foi possível preencher.", true]));
  };
  const on = (selector, action) =>
    root.querySelector(selector).addEventListener("click", guard(action));
  on(".fill", fillPage);
  on(".copy-user", () => copyText(login.usuario, "Usuário copiado."));
  on(".copy-password", async () => copyPassword((await secretOf(origin, login.id)).senha));
  on(".open", async () => openDetail(origin, login, { fill: fillPage, guard }));
  return root;
}

async function load() {
  const tab = await activeTab();
  const origin = originOf(tab);
  await ensureReady();
  await finishPairing();
  shown = "";
  showState("aberto");
  if (!origin) {
    showNotice(NOTICE.sem_site);
    return;
  }
  const { host } = new URL(origin);
  const logins = await listLogins(origin);
  if (!logins.length) {
    showNotice(NOTICE.sem_login.with(3, host));
    return;
  }
  $("site").textContent = `${host} · clique para preencher`;
  $("count").textContent = logins.length === 1 ? "1 login" : `${logins.length} logins`;
  $("logins").replaceChildren(...logins.map((login) => row(tab.id, origin, login)));
  $("notice").hidden = true;
  $("suggestions").hidden = false;
  $("count").hidden = $("vault").hidden;
}

export function startVault() {
  clearTimeout(retry);
  load().catch(showError);
}

async function tryUnlock(action) {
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
  startVault();
}

export function bindVault() {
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
