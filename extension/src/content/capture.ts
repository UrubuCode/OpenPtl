/**
 * Notices a login being submitted and, if it worked, offers to save it.
 *
 * "It worked" means the password form went away, on this page or the next
 * one. A wrong password usually leaves the form where it was, and then
 * nothing is offered — asking after a failed attempt would store the
 * password the person just got wrong.
 */
import { api } from "../browser.ts";
import { prefsReady } from "../background/prefs.ts";
import { t } from "../lang/index.ts";
import { find } from "./detect.ts";
import { createPanel } from "./overlay.ts";

declare global {
  // eslint-disable-next-line no-var
  var openptlCapture: boolean | undefined;
}

export function startCapture(): void {
  if (globalThis.openptlCapture) return;
  globalThis.openptlCapture = true;

  const WATCH_MS = 10_000;
  const STEP_MS = 400;
  const SETTLE_MS = 900;

  const ask = <T>(message: unknown): Promise<T | null> =>
    api.runtime.sendMessage(message).catch(() => null) as Promise<T | null>;

  const hasPassword = (): boolean =>
    ["login", "signup", "change"].includes(String(find().kind));

  let watching: ReturnType<typeof setInterval> | undefined;
  /** Something was already submitted on this page: `watch` decides the offer. */
  let sent = false;

  interface Offer {
    action: string;
    username?: string;
    title?: string;
    host?: string;
  }

  function watch(): void {
    clearInterval(watching);
    const end = Date.now() + WATCH_MS;
    watching = setInterval(async () => {
      const gone = !hasPassword();
      if (!gone && Date.now() < end) return;
      clearInterval(watching);
      if (gone) void offer(await ask<Offer>({ kind: "login_gone" }));
    }, STEP_MS);
  }

  function capture(): void {
    const { kind, user, password: current, fresh } = find();
    const username = user?.value.trim() ?? "";
    if (kind === "username") {
      if (username) void ask({ kind: "username_submitted", username });
      return;
    }
    const password = (fresh?.[0] ?? current)?.value;
    if (!password) return;
    sent = true;
    void ask({ kind: "login_submitted", username, password });
    watch();
  }

  // On the capture phase: the site may stop the event, or clear the fields
  // right after, and either would leave us with nothing to read.
  addEventListener("submit", capture, { capture: true });

  addEventListener(
    "keydown",
    (event: KeyboardEvent) => {
      const target = event.composedPath()[0] as Element | undefined;
      if (event.isTrusted && event.key === "Enter" && target?.localName === "input") capture();
    },
    { capture: true },
  );

  addEventListener(
    "click",
    (event: MouseEvent) => {
      if (!event.isTrusted) return;
      const pressed = event
        .composedPath()
        .some((node) =>
          (node as Element).matches?.(
            'button, input[type="submit"], input[type="button"], [role="button"], a',
          ),
        );
      if (pressed) capture();
    },
    { capture: true },
  );

  async function offer(found: Offer | null): Promise<void> {
    if (!found) return;
    await prefsReady();
    const update = found.action === "update";
    const panel = createPanel();

    const answer = async (reply: string): Promise<void> => {
      panel.close();
      const said = await ask<string>({ kind: "offer_answered", answer: reply });
      if (!said) return;
      const note = createPanel();
      note.text(said, "title");
      setTimeout(() => note.close(), 3000);
    };

    panel.text(
      update ? t("Update the password in OpenPtl?") : t("Save this login in OpenPtl?"),
      "title",
    );
    panel.text([found.username || t("No username"), update ? found.title : found.host].join(" · "));
    panel.buttons([
      [update ? t("Update") : t("Save"), () => void answer("yes"), true],
      [t("Review"), () => void answer("review")],
      [t("Not now"), () => void answer("no")],
    ]);
    panel.link(t("Never on this site"), () => void answer("never"));
  }

  // The login may have finished on the previous page. Wait for this one to
  // settle: a "wrong password" screen is sometimes built a moment later.
  setTimeout(async () => {
    // With a fast submit, two offers would fight over the screen and the
    // click would land on whichever won.
    if (window === top && !sent) {
      void offer(await ask<Offer>({ kind: "page_arrived", asks_password: hasPassword() }));
    }
  }, SETTLE_MS);
}
