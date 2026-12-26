/**
 * The refusals the route layer can answer, as stable codes.
 *
 * The CODE is the contract and the sentence is a diagnostic: OpenPtl answers
 * `{"error":"missing_scope","scope":"websites.fill"}` and never a translated
 * phrase, because a client that matched on the phrase would break the day
 * somebody improved the wording. Everything the person reads is looked up
 * from the code in `lang/`.
 *
 * Mirrors `Reply` in `src/http/mod.rs`. A code added there is added here.
 */

/** Every refusal `src/http` can produce, plus the two this channel adds. */
export const ERRORS = {
  /** 401 — this key is not an enrolled application. */
  unauthorizedApp: "unauthorized_app",
  /** 403 — enrolled, but the grant does not reach the route. */
  missingScope: "missing_scope",
  /** 403 — asked to widen its own permissions, which no client may do. */
  registerInWindowOnly: "register_in_window_only",
  /** 404 — no such route, or a connection that is not released. */
  unknownRoute: "unknown_route",
  /** 423 — the vault is closed. No route opens it. */
  vaultLocked: "vault_locked",
  /** 428 — the person has to answer in the OpenPtl window first. */
  waitingForPerson: "waiting_for_person",
  /** 405 — a method the channel does not carry. Added by `calls.rs`. */
  unknownMethod: "unknown_method",
  /** 503 — OpenPtl is starting, or its window has closed. */
  notReady: "not_ready",
} as const;

export type ErrorCode = (typeof ERRORS)[keyof typeof ERRORS];

/**
 * A refusal, carrying what the caller needs to act on it.
 *
 * `scope` is set on `missing_scope` only, and it is the reason this class
 * exists rather than a bare string: the extension's whole recovery from a
 * refusal is to tell the person WHICH permission to tick, and the id is the
 * only place that is written down.
 */
export class RouteError extends Error {
  constructor(
    readonly status: number,
    readonly code: string,
    readonly scope?: string,
  ) {
    super(`${status} ${code}${scope ? ` (${scope})` : ""}`);
    this.name = "RouteError";
  }

  /** The vault is closed: the person unlocks it in the OpenPtl window. */
  get isLocked(): boolean {
    return this.code === ERRORS.vaultLocked;
  }

  /** Not enrolled: the person pastes an enrolment code. */
  get needsEnrolment(): boolean {
    return this.code === ERRORS.unauthorizedApp;
  }

  /** OpenPtl is not running, or not up yet. Retrying later is the fix. */
  get isTransient(): boolean {
    return this.code === ERRORS.notReady;
  }
}
