/**
 * Filling a tab. Used by the popup, by the shortcuts and by the menu.
 */
import { api } from "../browser.ts";
import { codeOf, secretOf } from "../api/client.ts";
import type { LoginSummary } from "../api/types.ts";
import { copySecret } from "./clipboard.ts";
import { pref } from "./prefs.ts";

export async function activeTab(): Promise<chrome.tabs.Tab | undefined> {
  const [tab] = await api.tabs.query({ active: true, currentWindow: true });
  return tab;
}

/**
 * The tab's origin, or null when it is not a web page.
 *
 * Only http and https: a credential must never be typed into a
 * `file://`, a `chrome://` or an extension page, and the origin is what
 * the vault matches the login against.
 */
export function originOf(tab?: chrome.tabs.Tab): string | null {
  try {
    const url = new URL(tab?.url ?? "");
    return ["http:", "https:"].includes(url.protocol) ? url.origin : null;
  } catch {
    return null;
  }
}

/** Which frame holds the form, most useful first. */
const ORDER = ["login", "codigo", "troca", "usuario", "cadastro"] as const;

type FormKind = (typeof ORDER)[number];

interface FoundForm {
  frameId: number;
  result: FormKind;
}

const isForm = (value: unknown): value is FormKind =>
  typeof value === "string" && (ORDER as readonly string[]).includes(value);

declare global {
  // eslint-disable-next-line no-var
  var openptlForms:
    | {
        look(site: string): FormKind | null;
        fill(site: string, values: Record<string, string>): string;
      }
    | undefined;
}

async function findForm(tabId: number, origin: string): Promise<FoundForm | undefined> {
  const everywhere = { tabId, allFrames: true };
  await api.scripting.executeScript({ target: everywhere, files: ["inline.js"] });
  const frames = await api.scripting.executeScript({
    target: everywhere,
    func: (site: string) => globalThis.openptlForms?.look(site),
    args: [origin],
  });
  return frames
    .flatMap((frame) =>
      isForm(frame.result) ? [{ frameId: frame.frameId, result: frame.result }] : [],
    )
    .sort((left, right) => ORDER.indexOf(left.result) - ORDER.indexOf(right.result))[0];
}

/** There is a secret here: it goes to the chosen frame and nowhere else. */
async function write(
  tabId: number,
  frameId: number,
  origin: string,
  data: Record<string, string>,
): Promise<string> {
  // The tab may have changed site while the vault was answering.
  if (originOf(await api.tabs.get(tabId)) !== origin) return "origem_mudou";
  const [frame] = await api.scripting.executeScript({
    target: { tabId, frameIds: [frameId] },
    func: (site: string, values: Record<string, string>) =>
      globalThis.openptlForms!.fill(site, values),
    args: [origin, data],
  });
  return String(frame?.result ?? "");
}

export interface FillOutcome {
  outcome: string;
  codeCopied?: boolean;
}

export async function fillTab(
  tabId: number,
  origin: string,
  login: LoginSummary,
): Promise<FillOutcome> {
  const form = await findForm(tabId, origin);
  if (!form) return { outcome: "sem_campo" };
  if (form.result === "cadastro") return { outcome: "cadastro" };

  if (form.result === "codigo") {
    if (!login.tem_codigo) return { outcome: "sem_codigo" };
    const { codigo } = await codeOf(origin, login.item);
    return { outcome: await write(tabId, form.frameId, origin, { code: codigo }) };
  }

  const { usuario, senha } = await secretOf(origin, login.item);
  const outcome = await write(tabId, form.frameId, origin, { user: usuario, password: senha });
  const filled = ["preenchido", "so_senha"].includes(outcome);
  const codeCopied = Boolean(filled && login.tem_codigo && pref("copyCode"));
  if (codeCopied) {
    await copySecret((await codeOf(origin, login.item)).codigo, pref("clear"));
  }
  return { outcome, codeCopied };
}
