/**
 * Requests to the vault, in the screens' terms.
 *
 * Every call goes through `ready`, which turns "the vault is locked" and
 * "I do not know this extension" into a `NotReady` before any screen has a
 * chance to treat a refusal as data.
 */
import { call } from "../link/channel.ts";
import type { Reply } from "../link/port.ts";
import { NotReady, Problem } from "./errors.ts";
import type { Code, CompareResult, LoginSummary, Secret, VaultState } from "./types.ts";

function ready(reply: Reply): Reply {
  const data = (reply.data ?? {}) as Record<string, unknown>;
  if (reply.kind === "state" && data["state"] !== "ready") {
    throw new NotReady(String(data["state"]), data);
  }
  // The application did not recognize the channel: its identity changed,
  // and the only way back is pairing again.
  if (reply.kind === "erro") throw new NotReady("nao_pareado", data);
  return reply;
}

const dataOf = <T>(reply: Reply): T => (reply.data ?? {}) as T;

/** Passes when the vault is open and this extension is paired. */
export async function ensureReady(): Promise<void> {
  ready(await call("state"));
}

export async function vaultState(): Promise<VaultState> {
  try {
    ready(await call("state"));
    return { state: "ready" };
  } catch (error) {
    if (error instanceof NotReady) {
      return { state: error.state, ...(error.data as object) } as VaultState;
    }
    throw error;
  }
}

export async function listLogins(origin: string): Promise<{ logins: LoginSummary[] }> {
  return dataOf(ready(await call("list", { origin })));
}

/** Names, users and addresses of the whole vault. Still no password. */
export async function listAll(): Promise<{ logins: LoginSummary[] }> {
  return dataOf(ready(await call("list_all")));
}

export async function setFavorite(item: string, favorite: boolean): Promise<void> {
  ready(await call("favorite", { item, favorite }));
}

const ASK_MS = 800;

/**
 * Password and code of a login that does not belong to the open site.
 *
 * Waits for the person to confirm in the application window, polling. The
 * poll is deliberate: the answer is a human decision, there is no event to
 * subscribe to, and holding the bridge open for minutes would keep a
 * connection alive for nothing.
 */
export async function anySecret(item: string, asking: () => void): Promise<Secret> {
  for (let first = true; ; first = false) {
    const reply = ready(await call("reveal_any", { item }));
    if (reply.kind === "secret") return dataOf<Secret>(reply);
    if (reply.kind === "busy") {
      throw new Problem("O OpenPtl já está pedindo outra confirmação.");
    }
    if (reply.kind !== "waiting_confirmation") {
      throw new Problem("Este login não existe mais no cofre.");
    }
    if (first) asking();
    await new Promise((resolve) => setTimeout(resolve, ASK_MS));
  }
}

export async function secretOf(origin: string, item: string): Promise<Secret> {
  const reply = ready(await call("secret", { origin, item }));
  if (reply.kind !== "segredo") {
    throw new Problem("Este login não vale mais para este site.");
  }
  return dataOf(reply);
}

export async function codeOf(origin: string, item: string): Promise<Code> {
  const reply = ready(await call("code", { origin, item }));
  if (reply.kind !== "code") throw new Problem("Este login não tem código 2FA.");
  return dataOf(reply);
}

export async function oldPasswords(origin: string, item: string): Promise<unknown> {
  const reply = ready(await call("history", { origin, item }));
  if (reply.kind !== "history") {
    throw new Problem("Este login não vale mais para este site.");
  }
  return dataOf(reply);
}

export async function editableLogin(origin: string, item: string): Promise<unknown> {
  const reply = ready(await call("edit", { origin, item }));
  if (reply.kind !== "editable") {
    throw new Problem("Este login não vale mais para este site.");
  }
  return dataOf(reply);
}

/** `{ id }`, or `{ message }` when a field was refused. */
export async function saveLogin(
  origin: string,
  login: unknown,
): Promise<{ id?: string | undefined; message?: string | undefined }> {
  const reply = ready(await call("save", { origin, login }));
  const data = dataOf<{ message?: string; item?: string }>(reply);
  if (reply.kind === "invalid") return { message: data.message };
  if (reply.kind !== "saved") throw new Problem("Este login não existe mais no cofre.");
  return { id: data.item };
}

export async function compareLogin(
  origin: string,
  username: string,
  password: string,
): Promise<CompareResult> {
  return dataOf(ready(await call("compare", { origin, username, password })));
}

export async function updatePassword(
  origin: string,
  item: string,
  password: string,
): Promise<void> {
  const reply = ready(await call("update_password", { origin, item, password }));
  if (reply.kind !== "saved") throw new Problem("Este login não existe mais no cofre.");
}

/** Passkeys. The page decides what to do with the answer. */
export async function passkey(kind: string, fields: Record<string, unknown>): Promise<Reply> {
  return ready(await call(kind, fields));
}

export async function deleteLogin(origin: string, item: string): Promise<void> {
  ready(await call("delete", { origin, item }));
}

export async function lockVault(): Promise<void> {
  await call("lock");
}

/** The error message, or empty when it opened. */
export async function unlock(password: string): Promise<string> {
  const reply = await call("unlock", { password });
  const data = dataOf<{ attempts_left?: number }>(reply);
  if (reply.kind === "wrong_password") {
    return data.attempts_left
      ? `Senha errada. Restam ${data.attempts_left} tentativas.`
      : "Senha errada. Agora só dá para destrancar no OpenPtl.";
  }
  if (reply.kind === "attempts_exhausted") {
    return "Muitas tentativas. Destranque no OpenPtl.";
  }
  return "";
}

export async function unlockWithLedger(): Promise<string> {
  const reply = await call("unlock_ledger");
  return reply.kind === "ledger" ? String(dataOf<{ message?: string }>(reply).message ?? "") : "";
}
