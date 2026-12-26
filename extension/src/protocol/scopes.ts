/**
 * The permission ids, mirroring `src/permissions/catalogue.rs`.
 *
 * They are ids and not labels: OpenPtl answers `missing_scope` with the id,
 * the person ticks it in the Applications window, and the sentence they read
 * there is OpenPtl's, not ours. What this file is for is naming, in one
 * place, the handful this extension can possibly need — so that a refusal
 * can be turned into "ask for THIS" instead of a guess.
 *
 * # Only a leaf is ever granted
 *
 * `connections.sftp` is a heading on the consent screen and never an id.
 * Asking for a parent gets "none of those permissions exist", which is how
 * an afternoon disappears; the catalogue in Rust says the same thing at
 * greater length and is the authority.
 */

/** What this extension asks for, and nothing more. */
export const SCOPES = {
  /** List the site logins: name, user, addresses. Never a password. */
  websitesList: "websites.list",
  /** Read the password of one login, to fill it in. */
  websitesFill: "websites.fill",
  /** The vault labels, for the popup to say which vault is open. */
  vaultsList: "vaults.list",
} as const;

export type Scope = (typeof SCOPES)[keyof typeof SCOPES];

/**
 * The grant this extension cannot do its job without.
 *
 * Listing alone is a working extension — it shows the logins and copies a
 * user name. Filling is what needs the second one, and it is asked for when
 * the person first fills something rather than at enrolment, because a
 * permission granted before anything has been seen is a permission granted
 * blind.
 */
export const ESSENTIAL: readonly Scope[] = [SCOPES.websitesList];
