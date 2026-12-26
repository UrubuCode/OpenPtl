/**
 * The three DOM helpers the screens share. Nothing else belongs here.
 *
 * A file called `dom.ts` is where unrelated helpers collect, so this one
 * states its limit: find an element, swap the visible screen, show a
 * message. Anything that knows what a login IS goes to a screen.
 */

export const $ = <T extends HTMLElement = HTMLElement>(id: string): T =>
  document.getElementById(id) as T;

/** Shows one `<main>` and hides the rest. */
export function show(name: string): void {
  for (const screen of document.querySelectorAll("main")) {
    (screen as HTMLElement).hidden = screen.id !== name;
  }
  document.body.dataset["screen"] = name;
}

const TOAST_MS = 4000;
let hiding: ReturnType<typeof setTimeout> | undefined;

/** A short message at the bottom. `problem` colours it as a warning. */
export function toast(text: string, problem = false): void {
  const box = $("toast");
  box.dataset["kind"] = problem ? "problem" : "ok";
  box.textContent = text;
  box.hidden = false;
  clearTimeout(hiding);
  hiding = setTimeout(() => {
    box.hidden = true;
  }, TOAST_MS);
}

/**
 * Text into an element, never markup.
 *
 * Every string this extension renders — a login's title, a user name, a
 * site — is content somebody else wrote, and `innerHTML` is the one way it
 * could become script. There is no `innerHTML` anywhere in `ui/`, and this
 * is the helper that makes keeping it that way easy.
 */
export function text(element: Element, value: string): void {
  element.textContent = value;
}
