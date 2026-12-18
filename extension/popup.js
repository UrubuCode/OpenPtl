import { api, ask, NotReady } from "./api.js";
import { fillLogin } from "./fill.js";

/** Com o popup aberto, confere de novo se o OpenPtl já foi aberto. */
const RETRY_MS = 2000;

const NOTICE = {
  app_fechado: ["app", "closed", "O OpenPtl está fechado", "Abra o aplicativo neste computador para usar os seus logins."],
  trancado: ["lock", "locked", "O cofre está trancado", "Destranque na janela do OpenPtl. A senha mestre nunca é digitada aqui."],
  sem_login: ["key", "empty", "Nenhum login para este site", ""],
  sem_site: ["app", "empty", "Nada para preencher aqui", "Abra a página de login de um site e clique de novo no OpenPtl."],
};
const STATE = {
  app_fechado: ["closed", "Fechado"],
  trancado: ["locked", "Trancado"],
  aberto: ["open", "Aberto"],
};
const RESULT = {
  preenchido: ["check", "ok", "Preenchido. Confira e entre."],
  so_senha: ["check", "problem", "Preenchi só a senha: não achei o campo de usuário."],
  sem_campo_de_senha: ["warning", "problem", "Não achei um campo de senha nesta página."],
  origem_mudou: ["warning", "problem", "A página mudou de endereço. Nada foi preenchido."],
};

const $ = (id) => document.getElementById(id);

function icon(root, name) {
  root.querySelector("use").setAttribute("href", `#i-${name}`);
}

function showState(name) {
  const [kind, text] = STATE[name];
  $("state").dataset.kind = kind;
  $("state").textContent = text;
  $("state").hidden = false;
}

function showNotice([name, kind, title, text]) {
  const notice = $("notice");
  icon(notice, name);
  notice.dataset.kind = kind;
  notice.querySelector("h2").textContent = title;
  notice.querySelector("p").textContent = text;
  notice.hidden = false;
  $("logins").replaceChildren();
  $("result").hidden = true;
}

function showResult([name, kind, text]) {
  const result = $("result");
  icon(result, name);
  result.dataset.kind = kind;
  result.querySelector("span").textContent = text;
  result.hidden = false;
}

/** Fechado ou trancado: avisa e espera o usuário agir no OpenPtl. */
function showError(error) {
  if (error instanceof NotReady && NOTICE[error.estado]) {
    showState(error.estado);
    showNotice(NOTICE[error.estado]);
    setTimeout(start, RETRY_MS);
    return;
  }
  console.error(error);
  $("state").hidden = true;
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
  const secret = await ask("segredo", { origem: origin, item });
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

function row(tabId, origin, login) {
  const button = $("login").content.cloneNode(true).querySelector("button");
  button.querySelector(".avatar").textContent = [...login.titulo][0]?.toUpperCase() ?? "?";
  button.querySelector("strong").textContent = login.titulo;
  button.querySelector("small").textContent = login.usuario;
  button.addEventListener("click", async () => {
    const buttons = $("logins").querySelectorAll("button");
    buttons.forEach((each) => (each.disabled = true));
    try {
      const outcome = await fill(tabId, origin, login.id);
      showResult(RESULT[outcome] ?? ["warning", "problem", "Não foi possível preencher."]);
    } catch (error) {
      showError(error);
    }
    buttons.forEach((each) => (each.disabled = false));
  });
  return button;
}

async function load() {
  const tab = await activeTab();
  const origin = originOf(tab);
  await ask("estado");
  showState("aberto");
  if (!origin) {
    showNotice(NOTICE.sem_site);
    return;
  }
  const logins = await ask("listar", { origem: origin });
  const host = document.createElement("b");
  host.textContent = new URL(origin).host;
  if (!logins.length) {
    $("site").hidden = true;
    showNotice(NOTICE.sem_login.with(3, host.textContent));
    return;
  }
  $("site").replaceChildren("Logins para ", host);
  $("site").hidden = false;
  $("notice").hidden = true;
  $("logins").replaceChildren(...logins.map((login) => row(tab.id, origin, login)));
}

function start() {
  load().catch(showError);
}

start();
