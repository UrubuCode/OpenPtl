import { openDetail } from "./detail.js";
import { takePending } from "./draft.js";
import { bindEditor, openEditor, resumeDraft } from "./editor.js";
import { activeTab, fillTab, originOf } from "./fill-tab.js";
import { finishPairing, pairingCode, startPairing } from "./link.js";
import { ACTIONS } from "./quick.js";
import { ensureReady, listLogins, lockVault, NotReady, Problem, secretOf, unlock, unlockWithLedger } from "./requests.js";
import { $, copyPassword, copyUser, toast } from "./ui.js";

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
  so_senha: ["Preenchi a senha."],
  so_usuario: ["Preenchi o usuário. Avance e preencha de novo na tela da senha."],
  codigo: ["Código 2FA preenchido."],
  sem_codigo: ["A página pede um código, mas este login não tem chave 2FA.", true],
  cadastro: ["Esta página parece de cadastro. Use o Gerador para criar uma senha nova.", true],
  sem_campo: ["Não achei campos de login nesta página.", true],
  origem_mudou: ["A página mudou de endereço. Nada foi preenchido.", true],
};

function showState(name) {
  const [kind, label] = STATE[name];
  $("state").dataset.kind = kind;
  $("state").textContent = label;
  $("state").hidden = false;
  $("app-state").textContent = label;
  // O CSS mostra "novo" e "trancar" só com o cofre aberto.
  document.body.dataset.vault = name;
}

/** `extra` é a parte da tela que acompanha o aviso: conectar, código ou senha. */
function showNotice([name, kind, title, text], extra) {
  const notice = $("notice");
  icon(notice, name);
  notice.dataset.kind = kind;
  notice.querySelector("h2").textContent = title;
  notice.querySelector("p").textContent = text;
  for (const part of ["connect", "code", "unlock", "first"]) $(part).hidden = part !== extra;
  notice.hidden = false;
  $("suggestions").hidden = true;
  $("logins").replaceChildren();
  // Trancou com um login aberto na tela: sai dela e apaga o que mostrava.
  if (!$("back").hidden) $("back").click();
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
  if (error instanceof Problem) {
    toast(error.message, true);
    return;
  }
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

async function fillAndTell(tabId, origin, login) {
  const { outcome, codeCopied } = await fillTab(tabId, origin, login);
  const [text, problem] = RESULT[outcome] ?? ["Não foi possível preencher.", true];
  toast(codeCopied ? `${text} O código 2FA está copiado.` : text, problem);
}

/** Depois de salvar ou excluir: refaz a lista e, se pedido, preenche. */
function afterEdit(tabId, origin) {
  return async (login, fill) => {
    startVault();
    if (login && fill) await fillAndTell(tabId, origin, login);
  };
}

/** Clicar na linha preenche; os ícones copiam e abrem os detalhes. */
function row(tabId, origin, login) {
  const root = $("login").content.cloneNode(true).firstElementChild;
  root.querySelector(".avatar").textContent = [...login.titulo][0]?.toUpperCase() ?? "?";
  root.querySelector("strong").textContent = login.titulo;
  root.querySelector("small").textContent = login.usuario;
  root.querySelector(".fill").setAttribute("aria-label", `Preencher ${login.titulo}, ${login.usuario}`);

  const fillPage = () => fillAndTell(tabId, origin, login);
  const edit = () => openEditor(origin, login.id, afterEdit(tabId, origin));
  const on = (selector, action) =>
    root.querySelector(selector).addEventListener("click", guard(action));
  on(".fill", fillPage);
  on(".copy-user", () => copyUser(login.usuario));
  on(".copy-password", async () => copyPassword((await secretOf(origin, login.id)).senha));
  on(".open", async () => openDetail(origin, login, { fill: fillPage, edit, guard }));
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
    document.body.dataset.vault = "sem_site";
    showNotice(NOTICE.sem_site);
    return;
  }
  const { host } = new URL(origin);
  $("add").onclick = $("first").onclick = guard(() => openEditor(origin, "", afterEdit(tab.id, origin)));
  const logins = await listLogins(origin);
  const action = await takePending(tab, origin);
  // Na própria janela já retomada, a tela está certa.
  if ($("editor").hidden) await resumeDraft(origin, afterEdit(tab.id, origin));
  if (!logins.length) {
    showNotice(NOTICE.sem_login.with(3, host), "first");
    return;
  }
  $("site").textContent = `${host} · clique para preencher`;
  $("count").textContent = logins.length === 1 ? "1 login" : `${logins.length} logins`;
  $("logins").replaceChildren(...logins.map((login) => row(tab.id, origin, login)));
  $("notice").hidden = true;
  $("suggestions").hidden = false;
  $("count").hidden = $("vault").hidden;
  if (action && logins.length === 1) {
    const done = await ACTIONS[action](tab, origin, logins[0]);
    toast(done ? "Feito, como você tinha pedido." : "Não deu para concluir o que você pediu.", !done);
  }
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
  bindEditor(guard);
  $("lock").addEventListener(
    "click",
    guard(async () => {
      await lockVault();
      startVault();
    }),
  );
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
