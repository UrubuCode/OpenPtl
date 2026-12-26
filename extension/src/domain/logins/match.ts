/**
 * Which stored logins belong to the page in front of the person.
 *
 * # The origin comes from the tab, never from the page
 *
 * A page that could name its own origin would name any origin, and the
 * answer to "which logins are yours" would be whatever it claimed. Every
 * caller in this extension reads the origin from `tab.url`, which only the
 * browser writes.
 *
 * # This narrows a list; it does not protect a password
 *
 * OpenPtl serves `websites.fill` for ANY login in the vault — the scope
 * says so plainly — and the matching here runs on this side, so a
 * compromised extension could simply not call it. What this file buys is
 * that the right login is offered to the right page, which is a usability
 * property and a defence against the PAGE, not against this code. The
 * defence against this code is the grant, the window's confirmation and the
 * rate limit in `backend/browser/burst.rs`.
 */
import type { LoginSummary } from "../../protocol/index.ts";

/** The host of an address, or null when it is not one we can read. */
export function hostOf(address: string): string | null {
  try {
    const url = new URL(address);
    // Only the two schemes a login can belong to. A `file://` page has no
    // origin worth matching, and an extension page is not a site.
    if (url.protocol !== "https:" && url.protocol !== "http:") return null;
    return url.hostname.toLowerCase();
  } catch {
    return null;
  }
}

/**
 * Whether `stored` covers `host`.
 *
 * Suffix matching is deliberate and deliberately narrow: `accounts.site.com`
 * matches a login stored for `site.com`, and `evilsite.com` does NOT match
 * one stored for `site.com`, which a bare `endsWith` would wrongly allow.
 * The dot is what makes the difference, and leaving it out is the classic
 * way this check is got wrong.
 */
function covers(stored: string, host: string): boolean {
  if (stored === host) return true;
  return host.endsWith(`.${stored}`);
}

/** The logins stored for `host`, in the order OpenPtl listed them. */
export function loginsFor(
  logins: readonly LoginSummary[],
  host: string,
): readonly LoginSummary[] {
  return logins.filter((login) =>
    login.sites.some((site) => {
      const stored = hostOf(site) ?? hostOf(`https://${site}`);
      return stored !== null && covers(stored, host);
    }),
  );
}
