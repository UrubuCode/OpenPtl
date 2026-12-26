/**
 * Finding the user name and password fields on a page.
 *
 * # This runs in the page's world
 *
 * Everything here is reading a DOM the site controls. It must therefore
 * assume the DOM lies: a field can be hidden, zero-sized, inside a form
 * that posts somewhere else, or added by a script a moment ago. What it
 * must NEVER do is decide who gets a password — that decision was made
 * before this file ran, by the grant and by the origin the browser
 * reported, and nothing read here can widen it.
 */

/** The pair a fill needs. Either half may be missing. */
export interface Fields {
  readonly username: HTMLInputElement | null;
  readonly password: HTMLInputElement | null;
}

/**
 * Whether the person could actually type in this field.
 *
 * A hidden or disabled input is not a field: filling one puts a password
 * somewhere the person cannot see it, which is how a password ends up
 * submitted to a form they never looked at.
 */
function isUsable(field: HTMLInputElement): boolean {
  if (field.disabled || field.readOnly) return false;
  const box = field.getBoundingClientRect();
  if (box.width === 0 || box.height === 0) return false;
  return getComputedStyle(field).visibility !== "hidden";
}

const USERNAME_HINTS = [
  "username",
  "email",
  "user",
  "login",
  "usuario",
  "usuário",
  "e-mail",
] as const;

/**
 * Whether a field looks like the user name of a login.
 *
 * Attribute order matters: `autocomplete` is what the site itself declared
 * and is believed first, because a site that bothered to mark the field is
 * telling the truth about it. The name and id hints are the fallback for
 * the many that did not.
 */
function looksLikeUsername(field: HTMLInputElement): boolean {
  const complete = field.autocomplete.toLowerCase();
  if (complete === "username" || complete === "email") return true;
  if (field.type === "email") return true;
  if (field.type !== "text" && field.type !== "tel") return false;

  const haystack = `${field.name} ${field.id} ${field.getAttribute("aria-label") ?? ""}`;
  const text = haystack.toLowerCase();
  return USERNAME_HINTS.some((hint) => text.includes(hint));
}

/**
 * The fields of the login form, from `root`.
 *
 * The password is found first and the user name is then looked for in the
 * SAME form. Searching the document for "the first text input" is how a
 * site's newsletter box gets the user name while the login form below it
 * gets the password.
 */
export function findFields(root: Document = document): Fields {
  const passwords = [...root.querySelectorAll<HTMLInputElement>('input[type="password"]')].filter(
    isUsable,
  );
  const password = passwords[0] ?? null;

  const scope: ParentNode = password?.form ?? root;
  const username =
    [...scope.querySelectorAll<HTMLInputElement>("input")].filter(
      (field) => isUsable(field) && looksLikeUsername(field),
    )[0] ?? null;

  return { username, password };
}
