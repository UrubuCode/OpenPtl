import { api, ask } from "./api.js";
import { fillLogin } from "./fill.js";

const RESULT = {
  preenchido: "Preenchido. Confira e entre.",
  so_senha: "Só a senha foi preenchida: não achei o campo de usuário.",
  sem_campo_de_senha: "Não achei um campo de senha nesta página.",
  origem_mudou: "A página mudou de endereço. Nada foi preenchido.",
};

const status = document.getElementById("status");
const list = document.getElementById("logins");

async function activeTab() {
  const [tab] = await api.tabs.query({ active: true, currentWindow: true });
  return tab;
}

function originOf(tab) {
  const url = URL.parse(tab?.url ?? "");
  return url && ["http:", "https:"].includes(url.protocol) ? url.origin : null;
}

async function fill(tabId, origin, item) {
  status.textContent = "Preenchendo…";
  const secret = await ask("segredo", { origem: origin, item });
  const tab = await activeTab();
  if (tab.id !== tabId || originOf(tab) !== origin) {
    status.textContent = RESULT.origem_mudou;
    return;
  }
  // Sem `allFrames`: só o quadro principal.
  const [outcome] = await api.scripting.executeScript({
    target: { tabId },
    func: fillLogin,
    args: [origin, secret.usuario, secret.senha],
  });
  status.textContent = RESULT[outcome?.result] ?? "Não foi possível preencher.";
}

function show(error) {
  console.error(error);
  status.textContent = error.message;
}

function row(tabId, origin, login) {
  const button = document.createElement("button");
  const user = document.createElement("span");
  button.textContent = login.titulo;
  user.textContent = login.usuario;
  button.append(user);
  button.addEventListener("click", () => fill(tabId, origin, login.id).catch(show));
  return button;
}

async function start() {
  const tab = await activeTab();
  const origin = originOf(tab);
  if (!origin) {
    status.textContent = "Esta página não aceita preenchimento.";
    return;
  }
  document.getElementById("site").textContent = origin;
  const logins = await ask("listar", { origem: origin });
  list.replaceChildren(...logins.map((login) => row(tab.id, origin, login)));
  status.textContent = logins.length ? "" : "Nenhum login para este site.";
}

start().catch(show);
