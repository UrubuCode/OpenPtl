/**
 * Requests to the vault, in the screens' terms.
 *
 * Every call goes through `ready`, which turns "the vault is locked" and
 * "I do not know this extension" into a `NotReady` before any screen has a
 * chance to treat a refusal as data.
 */
import { t, tN } from "../lang/index.ts";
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
  if (reply.kind === "error") throw new NotReady("not_paired", data);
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

/**
 * The application names a login's id `id` in its lists and `item` in every
 * request that takes one. The screens use `item` throughout, so the lists
 * are normalized here, once, rather than in each screen.
 */
function named(reply: Reply): { logins: LoginSummary[] } {
  const rows = dataOf<unknown>(reply);
  const list = Array.isArray(rows) ? (rows as Array<Record<string, unknown>>) : [];
  return {
    logins: list.map((row) => ({ ...row, item: String(row["item"] ?? row["id"] ?? "") })) as LoginSummary[],
  };
}

export async function listLogins(origin: string): Promise<{ logins: LoginSummary[] }> {
  return named(ready(await call("list", { origin })));
}

/** Names, users and addresses of the whole vault. Still no password. */
export async function listAll(): Promise<{ logins: LoginSummary[] }> {
  return named(ready(await call("list_all")));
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
      throw new Problem(t("OpenPtl is already asking for another confirmation."));
    }
    if (reply.kind !== "waiting_confirmation") {
      throw new Problem(t("This login no longer exists in the vault."));
    }
    if (first) asking();
    await new Promise((resolve) => setTimeout(resolve, ASK_MS));
  }
}

export async function secretOf(origin: string, item: string): Promise<Secret> {
  const reply = ready(await call("secret", { origin, item }));
  if (reply.kind !== "secret") {
    throw new Problem(t("This login is no longer valid for this site."));
  }
  return dataOf(reply);
}

export async function codeOf(origin: string, item: string): Promise<Code> {
  const reply = ready(await call("code", { origin, item }));
  if (reply.kind !== "code") throw new Problem(t("This login has no 2FA code."));
  return dataOf(reply);
}

export async function oldPasswords(origin: string, item: string): Promise<unknown> {
  const reply = ready(await call("history", { origin, item }));
  if (reply.kind !== "history") {
    throw new Problem(t("This login is no longer valid for this site."));
  }
  return dataOf(reply);
}

export async function editableLogin(origin: string, item: string): Promise<unknown> {
  const reply = ready(await call("edit", { origin, item }));
  if (reply.kind !== "editable") {
    throw new Problem(t("This login is no longer valid for this site."));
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
  if (reply.kind !== "saved") throw new Problem(t("This login no longer exists in the vault."));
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
  if (reply.kind !== "saved") throw new Problem(t("This login no longer exists in the vault."));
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
      ? tN(
          "Wrong password. {n} attempt left.",
          "Wrong password. {n} attempts left.",
          data.attempts_left,
        )
      : t("Wrong password. Now it can only be unlocked in OpenPtl.");
  }
  if (reply.kind === "attempts_exhausted") {
    return t("Too many attempts. Unlock in OpenPtl.");
  }
  return "";
}

export async function unlockWithLedger(): Promise<string> {
  const reply = await call("unlock_ledger");
  return reply.kind === "ledger" ? String(dataOf<{ message?: string }>(reply).message ?? "") : "";
}
