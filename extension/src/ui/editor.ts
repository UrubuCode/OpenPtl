/**
 * The login form.
 */
import { deleteLogin, editableLogin, saveLogin } from "../api/client.ts";
import type { LoginSummary } from "../api/types.ts";
import { t } from "../lang/index.ts";
import { dropDraft, readDraft, rememberGenerated, saveDraft } from "../background/memory.ts";
import { generate } from "../background/password.ts";
import { pref } from "../background/prefs.ts";
import { $, show, toast } from "./dom.ts";

const CONFIRM_MS = 4000;

const TEXTS = ["title", "username", "password", "totp", "notes", "sites"] as const;
const CHECKS = ["exact", "drop_code"] as const;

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
  field("password").type = visible ? "text" : "password";
  $("editor-reveal").textContent = visible ? t("Hide") : t("Show");
}

function resetDelete(): void {
  clearTimeout(confirming);
  $("editor-delete").textContent = t("Delete login");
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
  toast(t("Check it and save."));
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
  title: string;
  username: string;
  password: string;
  has_code: boolean;
  notes: string;
  sites: string[];
  exact: boolean;
}

/** `item` empty creates. `done(login, fill)` runs after saving or deleting. */
export async function openEditor(origin: string, item: string, done: Done): Promise<void> {
  const login = (
    item
      ? await editableLogin(origin, item)
      : {
          item: "",
          title: "",
          username: "",
          password: "",
          has_code: false,
          notes: "",
          sites: [origin],
          exact: false,
        }
  ) as Editable;

  session = { origin, item: login.item, done, hasCode: login.has_code };
  for (const name of ["title", "username", "password", "notes"] as const) {
    field(name).value = login[name];
  }
  field("sites").value = login.sites.map(shortSite).join("\n");
  field("exact").checked = login.exact;
  field("totp").placeholder = login.has_code
    ? t("There is already a key. Type another to replace it.")
    : t("Optional: the key the site shows with the QR code");

  $("editor-drop-code").hidden = !login.has_code;
  reveal(false);
  resetDelete();
  $("editor-delete").hidden = !item;
  $("editor-error").textContent = "";
  show("editor", { title: item ? t("Edit login") : t("New login"), back: leave });
  field(item ? "title" : "username").focus();
}

async function save(fill: boolean): Promise<void> {
  if (!session) return;
  const { origin, item, done, hasCode } = session;
  const dropCode = hasCode && field("drop_code").checked;
  const typedCode = field("totp").value.trim();

  const { message, id } = await saveLogin(origin, {
    item,
    title: field("title").value,
    username: field("username").value,
    password: field("password").value,
    // Absent keeps the vault's key, which never comes over here.
    ...(typedCode || dropCode ? { totp: typedCode } : {}),
    notes: field("notes").value,
    sites: field("sites").value.split(/\s+/).filter(Boolean),
    exact: field("exact").checked,
  });

  if (message) {
    $("editor-error").textContent = message;
    return;
  }

  const login = {
    item: id ?? "",
    title: field("title").value,
    username: field("username").value,
    has_code: Boolean(typedCode) || (hasCode && !dropCode),
  } as LoginSummary;
  leave();
  toast(t("Login saved."));
  await done(login, fill);
}

export function bindEditor(guard: (action: () => Promise<void>) => (event: Event) => void): void {
  form().addEventListener("input", keepDraft);
  form().addEventListener("submit", (event) => {
    event.preventDefault();
    const submitter = (event as SubmitEvent).submitter as HTMLButtonElement | null;
    guard(() => save(submitter?.value === "fill"))({
      currentTarget: submitter,
    } as unknown as Event);
  });

  $("editor-reveal").addEventListener("click", () =>
    reveal(field("password").type === "password"),
  );
  $("editor-generate").addEventListener("click", () => {
    const { password } = generate(pref("generator"));
    field("password").value = password;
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
        button.textContent = t("Click again to delete");
        confirming = setTimeout(resetDelete, CONFIRM_MS);
        return;
      }
      if (!session) return;
      const { origin, item, done } = session;
      await deleteLogin(origin, item);
      leave();
      toast(t("Login in the OpenPtl trash for 30 days."));
      await done(null, false);
    }),
  );
}
