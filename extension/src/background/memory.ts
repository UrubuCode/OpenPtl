/**
 * What survives the popup closing: a half-filled form, a shortcut that hit
 * a locked vault, and recently generated passwords.
 *
 * All of it in `storage.session`, which is memory: it goes when the browser
 * does, and no page can read it. None of this is worth writing to disk, and
 * a generated password on disk would outlive the reason it existed.
 */
import { api, sessionStore } from "../browser.ts";

const DRAFT = "draft";
const PENDING = "pending_action";
const GENERATED = "generated";

const DRAFT_MS = 10 * 60 * 1000;
const PENDING_MS = 2 * 60 * 1000;
const GENERATED_LIMIT = 20;

interface Stamped {
  at: number;
}

async function take<T extends Stamped>(key: string, limit: number): Promise<T | null> {
  const stored = await sessionStore().get(key);
  const saved = stored[key] as T | undefined;
  return saved && Date.now() - saved.at < limit ? saved : null;
}

export interface Draft extends Stamped {
  origin: string;
  item?: string;
  values: Record<string, string>;
}

export function saveDraft(draft: Omit<Draft, "at">): Promise<void> {
  return sessionStore().set({ [DRAFT]: { ...draft, at: Date.now() } });
}

export const readDraft = (): Promise<Draft | null> => take<Draft>(DRAFT, DRAFT_MS);

export const dropDraft = (): Promise<void> => sessionStore().remove(DRAFT);

interface Pending extends Stamped {
  name: string;
  tabId: number;
  origin: string;
}

/** A shortcut or menu item that asked for something with the vault locked. */
export function savePending(name: string, tabId: number, origin: string): Promise<void> {
  return sessionStore().set({ [PENDING]: { name, tabId, origin, at: Date.now() } });
}

/**
 * Good once, and only for the same tab on the same site.
 *
 * Both checks matter: without the tab a pending action would fire on
 * whatever the person opened next, and without the origin it would fill
 * one site's credentials into another.
 */
export async function takePending(tabId: number, origin: string): Promise<string | null> {
  const pending = await take<Pending>(PENDING, PENDING_MS);
  await sessionStore().remove(PENDING);
  return pending?.tabId === tabId && pending.origin === origin ? pending.name : null;
}

export interface GeneratedEntry {
  password: string;
  at: number;
}

export async function generatedHistory(): Promise<GeneratedEntry[]> {
  const stored = await sessionStore().get(GENERATED);
  return (stored[GENERATED] as GeneratedEntry[] | undefined) ?? [];
}

/** Newest first, without repeats. */
export async function rememberGenerated(password: string): Promise<void> {
  const others = (await generatedHistory()).filter((entry) => entry.password !== password);
  const entry: GeneratedEntry = { password, at: Date.now() };
  await sessionStore().set({ [GENERATED]: [entry, ...others].slice(0, GENERATED_LIMIT) });
}

export const clearHistory = (): Promise<void> => sessionStore().remove(GENERATED);

export { api };
