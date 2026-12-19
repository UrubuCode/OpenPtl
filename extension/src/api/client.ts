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
  const data = (reply.dados ?? {}) as Record<string, unknown>;
  if (reply.tipo === "estado" && data["estado"] !== "pronto") {
    throw new NotReady(String(data["estado"]), data);
  }
  // The application did not recognize the channel: its identity changed,
  // and the only way back is pairing again.
  if (reply.tipo === "erro") throw new NotReady("nao_pareado", data);
  return reply;
}

const dataOf = <T>(reply: Reply): T => (reply.dados ?? {}) as T;

/** Passes when the vault is open and this extension is paired. */
export async function ensureReady(): Promise<void> {
  ready(await call("estado"));
}

export async function vaultState(): Promise<VaultState> {
  try {
    ready(await call("estado"));
    return { estado: "pronto" };
  } catch (error) {
    if (error instanceof NotReady) {
      return { estado: error.state, ...(error.data as object) } as VaultState;
    }
    throw error;
  }
}

export async function listLogins(origem: string): Promise<{ logins: LoginSummary[] }> {
  return dataOf(ready(await call("listar", { origem })));
}

/** Names, users and addresses of the whole vault. Still no password. */
export async function listAll(): Promise<{ logins: LoginSummary[] }> {
  return dataOf(ready(await call("listar_tudo")));
}

export async function setFavorite(item: string, favorito: boolean): Promise<void> {
  ready(await call("favoritar", { item, favorito }));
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
    const reply = ready(await call("revelar_outro", { item }));
    if (reply.tipo === "segredo") return dataOf<Secret>(reply);
    if (reply.tipo === "ocupado") {
      throw new Problem("O OpenPtl já está pedindo outra confirmação.");
    }
    if (reply.tipo !== "aguardando_confirmacao") {
      throw new Problem("Este login não existe mais no cofre.");
    }
    if (first) asking();
    await new Promise((resolve) => setTimeout(resolve, ASK_MS));
  }
}

export async function secretOf(origem: string, item: string): Promise<Secret> {
  const reply = ready(await call("segredo", { origem, item }));
  if (reply.tipo !== "segredo") {
    throw new Problem("Este login não vale mais para este site.");
  }
  return dataOf(reply);
}

export async function codeOf(origem: string, item: string): Promise<Code> {
  const reply = ready(await call("codigo", { origem, item }));
  if (reply.tipo !== "codigo") throw new Problem("Este login não tem código 2FA.");
  return dataOf(reply);
}

export async function oldPasswords(origem: string, item: string): Promise<unknown> {
  const reply = ready(await call("historico", { origem, item }));
  if (reply.tipo !== "historico") {
    throw new Problem("Este login não vale mais para este site.");
  }
  return dataOf(reply);
}

export async function editableLogin(origem: string, item: string): Promise<unknown> {
  const reply = ready(await call("editar", { origem, item }));
  if (reply.tipo !== "edicao") {
    throw new Problem("Este login não vale mais para este site.");
  }
  return dataOf(reply);
}

/** `{ id }`, or `{ mensagem }` when a field was refused. */
export async function saveLogin(
  origem: string,
  login: unknown,
): Promise<{ id?: string | undefined; mensagem?: string | undefined }> {
  const reply = ready(await call("salvar", { origem, login }));
  const data = dataOf<{ mensagem?: string; item?: string }>(reply);
  if (reply.tipo === "invalido") return { mensagem: data.mensagem };
  if (reply.tipo !== "salvo") throw new Problem("Este login não existe mais no cofre.");
  return { id: data.item };
}

export async function compareLogin(
  origem: string,
  usuario: string,
  senha: string,
): Promise<CompareResult> {
  return dataOf(ready(await call("conferir", { origem, usuario, senha })));
}

export async function updatePassword(
  origem: string,
  item: string,
  senha: string,
): Promise<void> {
  const reply = ready(await call("atualizar_senha", { origem, item, senha }));
  if (reply.tipo !== "salvo") throw new Problem("Este login não existe mais no cofre.");
}

/** Passkeys. The page decides what to do with the answer. */
export async function passkey(tipo: string, campos: Record<string, unknown>): Promise<Reply> {
  return ready(await call(tipo, campos));
}

export async function deleteLogin(origem: string, item: string): Promise<void> {
  ready(await call("excluir", { origem, item }));
}

export async function lockVault(): Promise<void> {
  await call("trancar");
}

/** The error message, or empty when it opened. */
export async function unlock(senha: string): Promise<string> {
  const reply = await call("destrancar", { senha });
  const data = dataOf<{ restantes?: number }>(reply);
  if (reply.tipo === "senha_errada") {
    return data.restantes
      ? `Senha errada. Restam ${data.restantes} tentativas.`
      : "Senha errada. Agora só dá para destrancar no OpenPtl.";
  }
  if (reply.tipo === "tentativas_esgotadas") {
    return "Muitas tentativas. Destranque no OpenPtl.";
  }
  return "";
}

export async function unlockWithLedger(): Promise<string> {
  const reply = await call("destrancar_ledger");
  return reply.tipo === "ledger" ? String(dataOf<{ mensagem?: string }>(reply).mensagem ?? "") : "";
}
