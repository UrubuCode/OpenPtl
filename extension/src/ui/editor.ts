/**
 * The login form.
 */
import { deleteLogin, editableLogin, saveLogin } from "../api/client.ts";
import type { LoginSummary } from "../api/types.ts";
import { dropDraft, readDraft, rememberGenerated, saveDraft } from "../background/memory.ts";
import { generate } from "../background/password.ts";
import { pref } from "../background/prefs.ts";
import { $, show, toast } from "./dom.ts";

const CONFIRM_MS = 4000;

const TEXTS = ["titulo", "usuario", "senha", "totp", "notas", "enderecos"] as const;
const CHECKS = ["exato", "sem_codigo"] as const;

type Done = (login: LoginSummary | null, fill: boolean) => Promise<void>;

interface Session {
  origin: string;
  item: string;
  done: Done;
  hasCode: boolean;
}

let session: Session | null = null;
let confirming: ReturnType<typeof setTimeout> | undefined;

const form = (): HTMLFormElement => $("editor").querySelector("form")!;
const field = (name: string): HTMLInputElement =>
  form().elements.namedItem(name) as HTMLInputElement;

const shortSite = (site: string): string => site.replace(/^https:\/\//, "");

function reveal(visible: boolean): void {
  field("senha").type = visible ? "text" : "password";
  $("editor-reveal").textContent = visible ? "Ocultar" : "Mostrar";
}

function resetDelete(): void {
  clearTimeout(confirming);
  $("editor-delete").textContent = "Excluir login";
  delete $("editor-delete").dataset["sure"];
}

/** Keeps what is on screen: clicking away closes the window without warning. */
function keepDraft(): void {
  if (!session) return;
  const values = Object.fromEntries([
    ...TEXTS.map((name) => [name, field(name).value]),
    ...CHECKS.map((name) => [name, field(name).checked]),
  ]) as Record<string, string>;
  saveDraft({ origin: session.origin, item: session.item, values }).catch(console.error);
}

/** Reopens the form that was left half-filled on this site. */
export async function resumeDraft(origin: string, done: Done): Promise<boolean> {
  const draft = await readDraft();
  if (draft?.origin !== origin) return false;
  await openEditor(origin, draft.item ?? "", done);
  // A draft may carry only part of it: the rest is what the vault has.
  for (const name of TEXTS) {
    if (name in draft.values) field(name).value = String(draft.values[name]);
  }
  for (const name of CHECKS) {
    if (name in draft.values) field(name).checked = Boolean(draft.values[name]);
  }
  toast("Confira e salve.");
  return true;
}

/** Wipes everything typed off the screen, the password included. */
function leave(): void {
  form().reset();
  reveal(false);
  resetDelete();
  $("editor-error").textContent = "";
  session = null;
  dropDraft().catch(console.error);
  show("vault");
}

interface Editable {
  item: string;
  titulo: string;
  usuario: string;
  senha: string;
  tem_codigo: boolean;
  notas: string;
  enderecos: string[];
  exato: boolean;
}

/** `item` empty creates. `done(login, fill)` runs after saving or deleting. */
export async function openEditor(origin: string, item: string, done: Done): Promise<void> {
  const login = (
    item
      ? await editableLogin(origin, item)
      : {
          item: "",
          titulo: "",
          usuario: "",
          senha: "",
          tem_codigo: false,
          notas: "",
          enderecos: [origin],
          exato: false,
        }
  ) as Editable;

  session = { origin, item: login.item, done, hasCode: login.tem_codigo };
  for (const name of ["titulo", "usuario", "senha", "notas"] as const) {
    field(name).value = login[name];
  }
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

async function save(fill: boolean): Promise<void> {
  if (!session) return;
  const { origin, item, done, hasCode } = session;
  const dropCode = hasCode && field("sem_codigo").checked;
  const typedCode = field("totp").value.trim();

  const { mensagem, id } = await saveLogin(origin, {
    item,
    titulo: field("titulo").value,
    usuario: field("usuario").value,
    senha: field("senha").value,
    // Absent keeps the vault's key, which never comes over here.
    ...(typedCode || dropCode ? { totp: typedCode } : {}),
    notas: field("notas").value,
    enderecos: field("enderecos").value.split(/\s+/).filter(Boolean),
    exato: field("exato").checked,
  });

  if (mensagem) {
    $("editor-error").textContent = mensagem;
    return;
  }

  const login = {
    item: id ?? "",
    titulo: field("titulo").value,
    usuario: field("usuario").value,
    tem_codigo: Boolean(typedCode) || (hasCode && !dropCode),
  } as LoginSummary;
  leave();
  toast("Login salvo.");
  await done(login, fill);
}

export function bindEditor(guard: (action: () => Promise<void>) => (event: Event) => void): void {
  form().addEventListener("input", keepDraft);
  form().addEventListener("submit", (event) => {
    event.preventDefault();
    const submitter = (event as SubmitEvent).submitter as HTMLButtonElement | null;
    guard(() => save(submitter?.value === "preencher"))({
      currentTarget: submitter,
    } as unknown as Event);
  });

  $("editor-reveal").addEventListener("click", () =>
    reveal(field("senha").type === "password"),
  );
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
      // Two clicks and not a dialog: the window is small, and a dialog
      // here would be dismissed by the click that opened it.
      if (!button.dataset["sure"]) {
        button.dataset["sure"] = "1";
        button.textContent = "Clique de novo para excluir";
        confirming = setTimeout(resetDelete, CONFIRM_MS);
        return;
      }
      if (!session) return;
      const { origin, item, done } = session;
      await deleteLogin(origin, item);
      leave();
      toast("Login na lixeira do OpenPtl por 30 dias.");
      await done(null, false);
    }),
  );
}
