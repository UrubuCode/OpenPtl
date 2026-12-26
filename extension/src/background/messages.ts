/**
 * The messages the popup and the content script send the service worker.
 *
 * # Why they exist at all
 *
 * Only the service worker talks to OpenPtl. The popup is a window that the
 * browser destroys the moment it loses focus, and a native port that dies
 * mid-request would leave a half-open channel; the content script runs
 * inside the page's process and must never be given a password it did not
 * ask for, let alone a port to ask on.
 *
 * # One request, one answer, discriminated
 *
 * Every message carries a `type` and the answer carries the same one, so a
 * reply can never be read as the answer to a different request. The union
 * is exhaustive and the router switches on it: adding a member without
 * handling it is a build error, which is the point.
 */
import type { ConnectionSummary, Identity, LoginSummary } from "../protocol/index.ts";
import type { Enrolment } from "../link/index.ts";

/** What the popup needs to draw itself, in one round trip. */
export interface Overview {
  /** Null when OpenPtl is not running or the vault is closed. */
  readonly identity: Identity | null;
  /** Why there is no identity, for the popup to say the right sentence. */
  readonly state: "ready" | "locked" | "not_enrolled" | "unavailable";
  /** The logins for the open tab. Empty while locked. */
  readonly logins: readonly LoginSummary[];
  /** The host the logins were matched against, for the popup to show it. */
  readonly host: string | null;
  /** Whether the grant reaches filling. Listing without filling is useful. */
  readonly canFill: boolean;
}

export type Request =
  | { readonly type: "overview" }
  | { readonly type: "enrol"; readonly code: string }
  | { readonly type: "fill"; readonly id: string }
  | {
      /**
       * Copies something that is NOT a secret — a user name, which the
       * overview already carried. It takes the text and not an id on
       * purpose: fetching the login again would spend a `websites.fill`
       * call and pull a password into memory in order to copy something
       * the popup was already holding.
       */
      readonly type: "copyText";
      readonly text: string;
    }
  | { readonly type: "copyPassword"; readonly id: string }
  | { readonly type: "lock" }
  | { readonly type: "connections" };

export type Answer =
  | { readonly type: "overview"; readonly overview: Overview }
  | { readonly type: "enrol"; readonly result: Enrolment }
  | { readonly type: "fill"; readonly filled: boolean }
  | { readonly type: "copyText" }
  | { readonly type: "copyPassword"; readonly copied: boolean }
  | { readonly type: "lock" }
  | { readonly type: "connections"; readonly connections: readonly ConnectionSummary[] }
  /**
   * Something refused. `code` is OpenPtl's stable code and `scope` is set
   * when it was `missing_scope` — the popup turns the pair into the one
   * sentence that tells the person which switch to tick.
   */
  | { readonly type: "refused"; readonly code: string; readonly scope?: string | undefined };
