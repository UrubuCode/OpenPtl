import { dropDraft, readDraft, saveDraft } from "./draft.js";
import { rememberGenerated } from "./history.js";
import { generate } from "./password.js";
import { pref } from "./prefs.js";
import { deleteLogin, editableLogin, saveLogin } from "./requests.js";
import { $, show, toast } from "./ui.js";

const CONFIRM_MS = 4000;

const form = $("editor").querySelector("form");
const field = (name) => form.elements[name];
let session = null;
let confirming;

const shortSite = (site) => site.replace(/^https:\/\//, "");

function reveal(visible) {
  field("senha").type = visible ? "text" : "password";
  $("editor-reveal").textContent = visible ? "Ocultar" : "Mostrar";
}

function resetDelete() {
  clearTimeout(confirming);
  $("editor-delete").textContent = "Excluir login";
  delete $("editor-delete").dataset.sure;
}

const TEXTS = ["titulo", "usuario", "senha", "totp", "notas", "enderecos"];
const CHECKS = ["exato", "sem_codigo"];

/** Guarda o que está na tela: clicar fora fecha a janela sem avisar. */
function keepDraft() {
  if (!session) return;
  const values = Object.fromEntries([
    ...TEXTS.map((name) => [name, field(name).value]),
    ...CHECKS.map((name) => [name, field(name).checked]),
  ]);
  saveDraft({ origin: session.origin, item: session.item, values }).catch(console.error);
}

/** Reabre o formulário que ficou pela metade neste site. */
export async function resumeDraft(origin, done) {
  const draft = await readDraft();
  if (draft?.origin !== origin) return false;
  await openEditor(origin, draft.item, done);
  // O rascunho pode trazer só uma parte: o resto é o que está no cofre.
  for (const name of TEXTS) if (name in draft.values) field(name).value = draft.values[name];
  for (const name of CHECKS) if (name in draft.values) field(name).checked = draft.values[name];
  toast("Confira e salve.");
  return true;
}

/** Tira da tela tudo o que foi digitado, inclusive a senha. */
function leave() {
  form.reset();
  reveal(false);
  resetDelete();
  $("editor-error").textContent = "";
  session = null;
  dropDraft().catch(console.error);
  show("vault");
}

/**
 * Formulário de login. `item` vazio cria. `done(login, fill)` roda depois de
 * salvar ou excluir; `login` vem vazio se foi excluído.
 */
export async function openEditor(origin, item, done) {
  const login = item
    ? await editableLogin(origin, item)
    : { item: "", titulo: "", usuario: "", senha: "", tem_codigo: false, notas: "", enderecos: [origin], exato: false };
  session = { origin, item: login.item, done, hasCode: login.tem_codigo };
  for (const name of ["titulo", "usuario", "senha", "notas"]) field(name).value = login[name];
  field("enderecos").value = login.enderecos.map(shortSite).join("\n");
  field("exato").checked = login.exato;
  field("totp").placeholder = login.tem_codigo
    ? "Já há uma chave. Digite outra para trocar."
    : "Opcional: a chave que o site mostra com o QR code";
  $("editor-drop-code").hidden = !login.tem_codigo;
  reveal(false);
  resetDelete();
  $("editor-delete").hidden = !item;
  $("editor-error").textContent = "";
  show("editor", { title: item ? "Editar login" : "Novo login", back: leave });
  field(item ? "titulo" : "usuario").focus();
}

async function save(fill) {
  const { origin, item, done, hasCode } = session;
  const dropCode = hasCode && field("sem_codigo").checked;
  const typedCode = field("totp").value.trim();
  const { mensagem, id } = await saveLogin(origin, {
    item,
    titulo: field("titulo").value,
    usuario: field("usuario").value,
    senha: field("senha").value,
    // Ausente mantém a chave do cofre, que nunca vem para cá.
    ...(typedCode || dropCode ? { totp: typedCode } : {}),
    notas: field("notas").value,
    enderecos: field("enderecos").value.split(/\s+/).filter(Boolean),
    exato: field("exato").checked,
  });
  if (mensagem) {
    $("editor-error").textContent = mensagem;
    return;
  }
  const login = { id, tem_codigo: Boolean(typedCode) || (hasCode && !dropCode) };
  leave();
  toast("Login salvo.");
  await done(login, fill);
}

export function bindEditor(guard) {
  form.addEventListener("input", keepDraft);
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    const { submitter } = event;
    guard(() => save(submitter?.value === "preencher"))({ currentTarget: submitter });
  });
  $("editor-reveal").addEventListener("click", () => reveal(field("senha").type === "password"));
  $("editor-generate").addEventListener("click", () => {
    const { password } = generate(pref("generator"));
    field("senha").value = password;
    reveal(true);
    keepDraft();
    rememberGenerated(password).catch(console.error);
  });
  $("editor-delete").addEventListener(
    "click",
    guard(async () => {
      const button = $("editor-delete");
      if (!button.dataset.sure) {
        button.dataset.sure = "1";
        button.textContent = "Clique de novo para excluir";
        confirming = setTimeout(resetDelete, CONFIRM_MS);
        return;
      }
      const { origin, item, done } = session;
      await deleteLogin(origin, item);
      leave();
      toast("Login na lixeira do OpenPtl por 30 dias.");
      await done(null, false);
    }),
  );
}
