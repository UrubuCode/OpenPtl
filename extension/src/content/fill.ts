/**
 * Putting a login into the page.
 *
 * Injected on demand, for one fill, into the tab the person had in front of
 * them. It is not a persistent content script: a script standing in every
 * page for the life of the browser is a far larger thing to justify to a
 * store reviewer, and to the person, than one that runs when they click.
 */
import { findFields } from "./fields.ts";

/**
 * Fills the form and reports whether anything was filled.
 *
 * Each value is set and then announced with `input` and `change`. Setting
 * `.value` alone updates what the person sees and tells the site nothing,
 * so a framework-driven form stays convinced the field is empty and the
 * submit button stays disabled — which looks exactly like the fill not
 * having happened.
 */
export function fillFields(username: string, password: string): boolean {
  const fields = findFields();
  let filled = false;

  if (fields.username && username) {
    setValue(fields.username, username);
    filled = true;
  }
  if (fields.password && password) {
    setValue(fields.password, password);
    filled = true;
  }
  // Focus goes to the password, so the person's next keystroke lands
  // somewhere sensible — and so they can see at a glance that it was filled.
  fields.password?.focus();
  return filled;
}

function setValue(field: HTMLInputElement, value: string): void {
  field.value = value;
  field.dispatchEvent(new Event("input", { bubbles: true }));
  field.dispatchEvent(new Event("change", { bubbles: true }));
}
