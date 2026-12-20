/**
 * One login's screen.
 *
 * The password is only asked of OpenPtl when revealed or copied, and it is
 * never kept in a variable: hiding wipes it from the screen, and closing
 * leaves nothing behind for the next login to inherit.
 */
import { codeOf, oldPasswords } from "../api/client.ts";
import type { LoginSummary, Secret } from "../api/types.ts";
import { inForce, t, tArgs } from "../lang/index.ts";
import {
  $,
  copyPassword,
  copyUser,
  emptyRow,
  icon,
  paintPassword,
  passwordRow,
  show,
} from "./dom.ts";

const HIDDEN = "••••••••••••";
let ticking: ReturnType<typeof setInterval> | undefined;

export interface LoginActions {
  here: boolean;
  origin: string;
  guard: (action: () => Promise<void>) => (event: Event) => void;
  secret: () => Promise<Secret>;
  fill: () => Promise<void>;
  edit: () => Promise<void>;
  open: () => Promise<void>;
  favorite: () => Promise<void>;
}

function paintCode(code: string): void {
  const half = code.length / 2;
  $("detail-code").textContent = `${code.slice(0, half)} ${code.slice(half)}`;
}

/** The 2FA code with its countdown. Asks OpenPtl for another when it expires. */
async function showCode(login: LoginSummary, actions: LoginActions): Promise<void> {
  const { origin, guard } = actions;
  clearInterval(ticking);
  const { code, seconds_left: secondsLeft = 0 } = await codeOf(origin, login.item);
  // The screen may have closed while the request went and came back.
  if ($("detail").hidden) return;

  paintCode(code);
  ($("detail-copy-code") as HTMLButtonElement).onclick = guard(() =>
    copyPassword(code, "code"),
  );

  const end = Date.now() + secondsLeft * 1000;
  const tick = (): void => {
    const left = Math.ceil((end - Date.now()) / 1000);
    $("detail-left").textContent = `${Math.max(0, left)} s`;
    if (left <= 0) showCode(login, actions).catch(() => clearInterval(ticking));
  };
  ticking = setInterval(tick, 500);
  tick();
}

export function openDetail(login: LoginSummary, actions: LoginActions): void {
  const { here, origin, guard } = actions;
  const reveal = $<HTMLButtonElement>("reveal");

  const label = (button: HTMLElement, text: string, name: string): void => {
    icon(button, name);
    button.title = text;
    button.setAttribute("aria-label", text);
  };
  const hide = (): void => {
    $("detail-password").textContent = HIDDEN;
    reveal.dataset["shown"] = "";
    label(reveal, t("Show password"), "eye");
  };
  const close = (): void => {
    clearInterval(ticking);
    hide();
    $("detail-old-list").replaceChildren();
    $("detail-code").textContent = "";
    $("detail-left").textContent = "";
    show("vault");
  };

  hide();
  $("detail-user").textContent = login.username;
  $("detail-site").textContent =
    (login.sites ?? []).map((site) => site.replace(/^https:\/\//, "")).join(", ") || t("None");
  label(
    $("detail-star"),
    login.favorite ? t("Remove from favorites") : t("Mark as favorite"),
    "star",
  );
  $("detail-star").dataset["on"] = login.favorite ? "1" : "";

  reveal.onclick = guard(async () => {
    if (reveal.dataset["shown"]) return hide();
    paintPassword($("detail-password"), (await actions.secret()).password);
    reveal.dataset["shown"] = "1";
    label(reveal, t("Hide password"), "eye-off");
  });
  ($("detail-star") as HTMLButtonElement).onclick = guard(async () => {
    await actions.favorite();
    close();
  });
  ($("detail-copy-user") as HTMLButtonElement).onclick = guard(() => copyUser(login.username));
  ($("detail-copy-password") as HTMLButtonElement).onclick = guard(async () =>
    copyPassword((await actions.secret()).password),
  );
  ($("detail-fill") as HTMLButtonElement).onclick = guard(actions.fill);
  ($("detail-open") as HTMLButtonElement).onclick = guard(actions.open);
  ($("detail-edit") as HTMLButtonElement).onclick = guard(async () => {
    close();
    await actions.edit();
  });
  ($("detail-old") as HTMLButtonElement).onclick = guard(async () => {
    const passwords = (await oldPasswords(origin, login.item)) as Array<{
      password: string;
      until: number;
    }>;
    $("detail-old").hidden = true;
    $("detail-old-list").hidden = false;
    const rows = passwords.map(({ password, until }) =>
      passwordRow(tArgs("until {}", new Date(until * 1000).toLocaleDateString(inForce())), password),
    );
    $("detail-old-list").replaceChildren(
      ...(rows.length ? rows : [emptyRow(t("No password changes so far."))]),
    );
  });

  // From another site: no filling here, and editing happens in the app.
  $("detail-fill").hidden = !here;
  $("detail-edit").hidden = !here;
  $("detail-old").hidden = !here;
  $("detail-open").hidden = here || !(login.sites ?? []).length;
  $("detail-other").hidden = here;
  $("detail-old-list").hidden = true;
  show("detail", { title: login.title, back: close });

  $("detail-code-row").hidden = !login.has_code;
  if (!login.has_code) return;

  if (here) {
    guard(() => showCode(login, actions))({
      currentTarget: $("detail-copy-code"),
    } as unknown as Event);
  } else {
    $("detail-code").textContent = "••• •••";
    ($("detail-copy-code") as HTMLButtonElement).onclick = guard(async () => {
      const code = (await actions.secret()).code ?? "";
      paintCode(code);
      await copyPassword(code, "code");
    });
  }
}
