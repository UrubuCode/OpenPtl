/**
 * What shows while the vault cannot answer: application closed, locked,
 * not paired, or waiting for the pairing code.
 */
import { finishPairing, pairingCode, startPairing } from "../link/pairing.ts";
import { unlock, unlockWithLedger } from "../api/client.ts";
import { NotReady } from "../api/errors.ts";
import { $, icon } from "./dom.ts";

/** With the window open, check again whether something changed. */
const RETRY_MS = 2000;

type Notice = [string, string, string, string];

const NOTICE: Record<string, Notice> = {
  app_fechado: [
    "app",
    "closed",
    "O OpenPtl está fechado",
    "Abra o aplicativo neste computador para usar os seus logins.",
  ],
  trancado: [
    "lock",
    "locked",
    "O cofre está trancado",
    "Destranque por aqui ou na janela do OpenPtl.",
  ],
  trancado_sem_par: [
    "lock",
    "locked",
    "O cofre está trancado",
    "Na primeira vez, conecte esta extensão. Em seguida você digita a password mestre aqui mesmo.",
  ],
  nao_pareado: [
    "app",
    "empty",
    "Conecte ao OpenPtl",
    "Só depois de você confirmar no aplicativo esta extensão vê os seus logins.",
  ],
  aguardando: [
    "key",
    "empty",
    "Digite este código no OpenPtl",
    "A janela do aplicativo está pedindo. Se fechar aqui, o código continua valendo.",
  ],
};

const STATE: Record<string, [string, string]> = {
  app_fechado: ["closed", "Fechado"],
  trancado: ["locked", "Trancado"],
  trancado_sem_par: ["locked", "Trancado"],
  nao_pareado: ["closed", "Não conectado"],
  aguardando: ["locked", "Aguardando"],
  aberto: ["open", "Aberto"],
  sem_site: ["open", "Aberto"],
  erro: ["closed", "Sem conexão"],
};

export function showState(name: string): void {
  clearTimeout(retry);
  if (name === "aberto" || name === "sem_site") shown = "";
  const [kind, label] = STATE[name] ?? STATE["erro"]!;
  $("state").dataset["kind"] = kind;
  $("state").textContent = label;
  $("state").hidden = false;
  $("app-state").textContent = label;
  // The CSS shows "new" and "lock" only with the vault open.
  document.body.dataset["vault"] = name;
}

let forget: () => void = () => {};

/** `extra` is the part of the screen under the notice. */
export function showNotice([name, kind, title, text]: Notice, extra?: string): void {
  const notice = $("notice");
  icon(notice, name);
  notice.dataset["kind"] = kind;
  notice.querySelector("h2")!.textContent = title;
  notice.querySelector("p")!.textContent = text;
  for (const part of ["connect", "code", "unlock"]) $(part).hidden = part !== extra;
  notice.hidden = false;

  // Locked with a login open on screen: leave it and wipe what it showed.
  if (!$("back").hidden) ($("back") as HTMLButtonElement).click();
  forget();
  $("count").hidden = true;
}

let retry: ReturnType<typeof setTimeout> | undefined;
let shown = "";

/** Waits for the person to act in OpenPtl, without rebuilding the screen
 * they are typing into. */
async function wait(error: NotReady, again: () => void): Promise<void> {
  let state = error.state;
  const code = await pairingCode();
  if (state === "trancado" && !("ledger" in error.data)) state = "trancado_sem_par";
  if (state === "aguardando" && !code) state = "nao_pareado";

  if (shown !== state + code) {
    showState(state);
    shown = state + code;
    const extra = {
      nao_pareado: "connect",
      trancado_sem_par: "connect",
      aguardando: "code",
      trancado: "unlock",
    }[state];
    showNotice(NOTICE[state]!, extra);

    if (extra === "code" && code) {
      $("code").textContent = `${code.slice(0, 3)} ${code.slice(3)}`;
    }
    if (extra === "unlock") {
      $("unlock-ledger").hidden = !error.data["ledger"];
      $("unlock-error").textContent = "";
      $("master").focus();
    }
  }
  clearTimeout(retry);
  retry = setTimeout(again, RETRY_MS);
}

/** Shows why the vault did not answer, and tries again with `again`. */
export function waitForApp(error: unknown, again: () => void): void {
  clearTimeout(retry);
  if (error instanceof NotReady && NOTICE[error.state]) {
    wait(error, again).catch(console.error);
    return;
  }
  console.error(error);
  showState("erro");
  shown = "";
  showNotice([
    "warning",
    "error",
    "Não consegui falar com o OpenPtl",
    error instanceof Error ? error.message : String(error),
  ]);
}

/** `onForget` wipes from the screen whatever came out of the vault. */
export function setForget(onForget: () => void): void {
  forget = onForget;
}

export function bindStatus(
  guard: (action: () => Promise<void>) => (event: Event) => void,
  again: () => void,
): void {
  const tryUnlock = async (action: () => Promise<string>): Promise<void> => {
    clearTimeout(retry);
    const controls = $("unlock").querySelectorAll("input, button");
    for (const control of controls) (control as HTMLInputElement).disabled = true;
    try {
      const problem = await action();
      $("unlock-error").textContent = problem;
      if (!problem) shown = "";
    } catch (error) {
      $("unlock-error").textContent = error instanceof Error ? error.message : String(error);
    }
    for (const control of controls) (control as HTMLInputElement).disabled = false;
    again();
  };

  $("connect").addEventListener(
    "click",
    guard(async () => {
      await finishPairing();
      const reply = await startPairing();
      const data = (reply.data ?? {}) as Record<string, unknown>;
      throw new NotReady(String(data["state"] ?? "nao_pareado"), data);
    }),
  );

  $("unlock").addEventListener("submit", (event) => {
    event.preventDefault();
    const field = $<HTMLInputElement>("master");
    const password = field.value;
    // Out of the field before anything else happens.
    field.value = "";
    if (password) void tryUnlock(() => unlock(password));
  });

  $("unlock-ledger").addEventListener("click", () => {
    $("unlock-error").textContent = "Confirme no Ledger.";
    void tryUnlock(unlockWithLedger);
  });
}
