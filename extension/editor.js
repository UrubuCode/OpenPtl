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

/** Tira da tela tudo o que foi digitado, inclusive a senha. */
function leave() {
  form.reset();
  reveal(false);
  resetDelete();
  $("editor-error").textContent = "";
  session = null;
  show("vault");
}

/**
 * Formulário de login. `item` vazio cria. `done(login, fill)` roda depois de
 * salvar ou excluir; `login` vem vazio se foi excluído.
 */
export async function openEditor(origin, item, done) {
  const login = item
    ? await editableLogin(origin, item)
    : { item: "", titulo: "", usuario: "", senha: "", totp: "", notas: "", enderecos: [origin], exato: false };
  session = { origin, item: login.item, done };
  for (const name of ["titulo", "usuario", "senha", "totp", "notas"]) field(name).value = login[name];
  field("enderecos").value = login.enderecos.map(shortSite).join("\n");
  field("exato").checked = login.exato;
  reveal(false);
  resetDelete();
  $("editor-delete").hidden = !item;
  $("editor-error").textContent = "";
  show("editor", { title: item ? "Editar login" : "Novo login", back: leave });
  field(item ? "titulo" : "usuario").focus();
}

async function save(fill) {
  const { origin, item, done } = session;
  const { mensagem, id } = await saveLogin(origin, {
    item,
    titulo: field("titulo").value,
    usuario: field("usuario").value,
    senha: field("senha").value,
    totp: field("totp").value.trim(),
    notas: field("notas").value,
    enderecos: field("enderecos").value.split(/\s+/).filter(Boolean),
    exato: field("exato").checked,
  });
  if (mensagem) {
    $("editor-error").textContent = mensagem;
    return;
  }
  const login = { id, tem_codigo: Boolean(field("totp").value.trim()) };
  leave();
  toast("Login salvo.");
  await done(login, fill);
}

export function bindEditor(guard) {
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    const { submitter } = event;
    guard(() => save(submitter?.value === "preencher"))({ currentTarget: submitter });
  });
  $("editor-reveal").addEventListener("click", () => reveal(field("senha").type === "password"));
  $("editor-generate").addEventListener("click", () => {
    field("senha").value = generate(pref("generator")).password;
    reveal(true);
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
      toast("Login excluído.");
      await done(null, false);
    }),
  );
}
