import { api, ask, NotReady } from "./api.js";
import { openDetail } from "./detail.js";
import { fillLogin } from "./fill.js";
import { $, copyPassword, copyText, icon, toast } from "./ui.js";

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
  erro: ["closed", "Sem conexão"],
};
const RESULT = {
  preenchido: ["Preenchido. Confira e entre."],
  so_senha: ["Preenchi só a senha: não achei o campo de usuário.", true],
  sem_campo_de_senha: ["Não achei um campo de senha nesta página.", true],
  origem_mudou: ["A página mudou de endereço. Nada foi preenchido.", true],
};

function showState(name) {
  const [kind, text] = STATE[name];
  $("state").dataset.kind = kind;
  $("state").textContent = text;
  $("state").hidden = false;
  $("app-state").textContent = text;
}

function showNotice([name, kind, title, text]) {
  const notice = $("notice");
  icon(notice, name);
  notice.dataset.kind = kind;
  notice.querySelector("h2").textContent = title;
  notice.querySelector("p").textContent = text;
  notice.hidden = false;
  $("suggestions").hidden = true;
  $("logins").replaceChildren();
  // Trancou com um login aberto na tela: sai dela e apaga o que mostrava.
  if (!$("detail").hidden) $("back").click();
  $("count").hidden = true;
}

/** Fechado ou trancado: avisa e espera o usuário agir no OpenPtl. */
function showError(error) {
  if (error instanceof NotReady && NOTICE[error.estado]) {
    showState(error.estado);
    showNotice(NOTICE[error.estado]);
    setTimeout(startVault, RETRY_MS);
    return;
  }
  console.error(error);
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
  on(".copy-password", async () => {
    const { senha } = await ask("segredo", { origem: origin, item: login.id });
    await copyPassword(senha);
  });
  on(".open", async () => openDetail(origin, login, { fill: fillPage, guard }));
  return root;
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
  const { host } = new URL(origin);
  const logins = await ask("listar", { origem: origin });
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
  load().catch(showError);
}
