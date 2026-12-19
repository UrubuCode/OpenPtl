/**
 * Recognizes a frame's login fields and writes into them.
 *
 * Runs inside the page, in the extension's isolated world: the page can
 * neither see nor call anything here. The filling and the field icon both
 * go through this module, so that the two can never disagree about what a
 * form is — a disagreement there shows up as "the icon offered to fill and
 * nothing happened".
 */
import { api } from "../browser.ts";

// Portuguese and English, unaccented: `plain` strips the accents first.
const USER =
  /user|login|e-?mail|usuario|account|conta\b|cpf|cnpj|matricula|identif|phone|telefone|celular/;
const SEARCH = /search|busca|pesquis|query|\bq\b/;
const NEWSLETTER = /newsletter|subscri|assin(e|ar|atura)|novidades/;
const NEW_PASSWORD =
  /\bnew|nova|novo|confirm|repe(at|tir|ta)|again|retype|verify|create|crie|criar|cadastr|regist|sign-?up/;
const CONFIRM = /confirm|repe(at|tir|ta)|again|retype|verify/;
const CODE =
  /\botp|one-?time|totp|2fa|mfa|two-?factor|verification|verificacao|authenticat|auth-?code|security-?code|codigo|\btoken|\bpin\b/;
const CODE_TYPES = ["text", "tel", "number", "password"];

export type FormKind = "login" | "usuario" | "codigo" | "cadastro" | "troca" | null;

export interface Found {
  kind: FormKind;
  user?: HTMLInputElement | null;
  password?: HTMLInputElement | null;
  fresh?: HTMLInputElement[];
  code?: HTMLInputElement[];
}

export interface FillData {
  user?: string;
  password?: string;
  code?: string;
}

type WithShadow = Element & { openOrClosedShadowRoot?: ShadowRoot | null };

function shadowOf(element: Element): ShadowRoot | null | undefined {
  // The first is Firefox's, the second Chrome's. Both reach a closed root,
  // which is where component libraries put their inputs.
  const dom = (api as unknown as { dom?: { openOrClosedShadowRoot?(el: Element): ShadowRoot } }).dom;
  return (
    (element as WithShadow).openOrClosedShadowRoot ??
    dom?.openOrClosedShadowRoot?.(element) ??
    element.shadowRoot
  );
}

/** Every `input`, components included, in page order. */
function allInputs(root: ParentNode = document, found: HTMLInputElement[] = []): HTMLInputElement[] {
  for (const element of root.querySelectorAll("*")) {
    if (element.localName === "input") {
      found.push(element as HTMLInputElement);
    } else if (
      element.localName.includes("-") ||
      ["div", "span", "section", "main"].includes(element.localName)
    ) {
      const shadow = shadowOf(element);
      if (shadow) allInputs(shadow, found);
    }
  }
  return found;
}

function usable(field: HTMLInputElement): boolean {
  if (field.disabled || field.readOnly) return false;
  const box = field.getBoundingClientRect();
  return (
    box.width > 8 &&
    box.height > 8 &&
    field.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true })
  );
}

const plain = (text: string): string =>
  text
    .normalize("NFD")
    .replace(/[\u0300-\u036f]/g, "")
    // `novaSenha` and `nova_senha` become separate words.
    .replace(/([a-z])([A-Z])/g, "$1 $2")
    .replace(/_/g, " ")
    .toLowerCase();

const ownHints = (element: Element | null | undefined): string =>
  ["name", "id", "placeholder", "aria-label", "title", "data-testid"]
    .map((name) => element?.getAttribute?.(name) ?? "")
    .join(" ");

function hints(field: HTMLInputElement): string {
  const labels = [...(field.labels ?? [])].map((label) => label.textContent?.slice(0, 80) ?? "");
  return plain(`${ownHints(field)} ${labels.join(" ")}`);
}

const auto = (field: HTMLInputElement): string[] => field.autocomplete.toLowerCase().split(/\s+/);
const isText = (field: HTMLInputElement): boolean =>
  ["text", "email", "tel", "url"].includes(field.type);
const isSearch = (field: HTMLInputElement): boolean =>
  field.type === "search" || field.role === "searchbox" || SEARCH.test(hints(field));

const up = (node: Node): Node | null =>
  node.parentNode ?? (node as ShadowRoot).host ?? null;

function contains(box: Node, node: Node): boolean {
  for (let at: Node | null = node; at; at = up(at)) if (at === box) return true;
  return false;
}

/** Text fields that could be the user for this password. */
function candidates(password: HTMLInputElement, fields: HTMLInputElement[]): HTMLInputElement[] {
  const before = fields
    .slice(0, fields.indexOf(password))
    .filter(
      (field) => isText(field) && !isSearch(field) && !auto(field).includes("one-time-code"),
    );
  if (password.form) return before.filter((field) => field.form === password.form);

  // No `<form>`: the smallest block around the password that holds one. That
  // keeps the header's search box out when the step has only the password.
  const limit = document.body;
  for (let box = up(password), steps = 0; box && box !== limit && steps < 8; box = up(box), steps++) {
    const inside = before.filter((field) => contains(box, field));
    if (inside.length) return inside;
  }
  return [];
}

function userFor(
  password: HTMLInputElement | undefined,
  fields: HTMLInputElement[],
): HTMLInputElement | null {
  if (!password) return null;
  const found = candidates(password, fields);
  return (
    found.find((field) => auto(field).includes("username")) ??
    found.findLast(
      (field) =>
        auto(field).includes("email") || USER.test(hints(field)) || field.type === "email",
    ) ??
    found.at(-1) ??
    null
  );
}

function codeFields(fields: HTMLInputElement[]): HTMLInputElement[] {
  const marked = fields.filter((field) => auto(field).includes("one-time-code"));
  // One little box per digit.
  const boxes = fields.filter(
    (field) => field.maxLength === 1 && CODE_TYPES.includes(field.type),
  );
  if (boxes.length >= 6 && boxes.length <= 8) return boxes;
  if (marked.length) return marked.slice(0, 1);

  const named = fields.filter(
    (field) =>
      CODE_TYPES.includes(field.type) &&
      CODE.test(hints(field)) &&
      !USER.test(hints(field)) &&
      !isSearch(field),
  );
  return named.length === 1 ? named : [];
}

/** First step of a two-step login: the user alone, no password in sight. */
function loneUser(fields: HTMLInputElement[]): HTMLInputElement | null {
  const marked = fields.find((field) => auto(field).includes("username"));
  if (marked) return marked;

  const texts = fields.filter((field) => isText(field) && !isSearch(field));
  const only = texts[0];
  if (texts.length !== 1 || !only) return null;
  if (!(USER.test(hints(only)) || only.type === "email")) return null;

  // A newsletter box looks exactly like a one-field login, and filling it
  // with someone's e-mail is both wrong and embarrassing.
  const form = only.form;
  const around = plain(
    `${ownHints(form)} ${form?.getAttribute("action") ?? ""} ${hints(only)} ${
      form?.textContent?.slice(0, 300) ?? ""
    }`,
  );
  return NEWSLETTER.test(around) ? null : only;
}

/**
 * What this frame has:
 * - `login`: a password, and a user when there is one;
 * - `usuario`: only a user, the first step;
 * - `codigo`: a code, one field or one per digit;
 * - `cadastro`: the new passwords, and a user;
 * - `troca`: `password` is the current one and `fresh` the new ones.
 */
export function find(): Found {
  const fields = allInputs().filter(usable);
  const passwords = fields.filter((field) => field.type === "password");
  const code = codeFields(fields);

  if (code.length && (!passwords.length || passwords.every((field) => code.includes(field)))) {
    return { kind: "codigo", code };
  }
  if (!passwords.length) {
    const user = loneUser(fields);
    return user ? { kind: "usuario", user } : { kind: null };
  }

  const current = passwords.find((field) => auto(field).includes("current-password"));
  let fresh = passwords.filter((field) => auto(field).includes("new-password"));
  if (!fresh.length) {
    fresh = passwords.filter((field) => field !== current && NEW_PASSWORD.test(hints(field)));
  }

  // Whatever comes right before "confirm the password" is a new one too.
  for (const field of [...fresh]) {
    const before = passwords[passwords.indexOf(field) - 1];
    if (CONFIRM.test(hints(field)) && before && before !== current && !fresh.includes(before)) {
      fresh.unshift(before);
    }
  }
  // Several passwords and no hint at all: two is a signup, three a change.
  if (!fresh.length && !current && passwords.length > 1) {
    fresh = passwords.slice(passwords.length === 2 ? 0 : 1);
  }

  const password = current ?? passwords.find((field) => !fresh.includes(field));
  if (!password) return { kind: "cadastro", fresh, user: userFor(fresh[0], fields) };
  if (fresh.length) return { kind: "troca", password, fresh, user: null };
  return { kind: "login", password, user: userFor(password, fields) };
}

/**
 * Writes and tells the page about it.
 *
 * The two events are not decoration: a framework that only watches `input`
 * never learns the value changed, and the form submits empty.
 */
export function write(field: HTMLInputElement, value: string): void {
  field.focus();
  field.value = value;
  field.dispatchEvent(
    new InputEvent("input", {
      bubbles: true,
      composed: true,
      inputType: "insertText",
      data: value,
    }),
  );
  field.dispatchEvent(new Event("change", { bubbles: true, composed: true }));
}

/**
 * Is the whole page, up to the top, the same site?
 *
 * A login form inside an iframe belonging to someone else is the classic
 * way of harvesting credentials from a page the person trusts.
 */
export function sameSite(origin: string): boolean {
  try {
    for (let frame: Window = window; ; frame = frame.parent) {
      // Throws when the frame belongs to another site, which is the answer.
      if (frame.location.origin !== origin) return false;
      if (frame === frame.parent) return true;
    }
  } catch {
    return false;
  }
}

/** Only says what is here; receives no secret. */
export function look(origin: string): FormKind {
  return sameSite(origin) ? find().kind : null;
}

/** Writes, and returns a code. `data`: `user`, `password` or `code`. */
export function fill(origin: string, data: FillData): string {
  // Last check: the page may have changed after the click.
  if (!sameSite(origin)) return "origem_mudou";

  const { kind, user, password, code } = find();
  if (kind === "codigo" && data.code) {
    const digits = code ?? [];
    if (digits.length === 1) write(digits[0]!, data.code);
    else digits.forEach((field, index) => write(field, data.code![index] ?? ""));
    return "codigo";
  }
  if (kind === "usuario" && user) {
    write(user, data.user ?? "");
    return "so_usuario";
  }
  if (!password) return kind === "cadastro" ? "cadastro" : "sem_campo";

  if (user) write(user, data.user ?? "");
  write(password, data.password ?? "");
  return user || kind === "troca" ? "preenchido" : "so_senha";
}
