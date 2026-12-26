/**
 * The routes, as functions. The only place a path is written.
 *
 * A path typed at a call site is a path that gets typed differently at the
 * next one, and `/v1/websites/<id>/secret` is not something to spell twice.
 * Each function returns the request the transport sends, already typed with
 * what the route answers — which is what makes a wrong field a build error
 * rather than `undefined` arriving in the popup.
 *
 * Mirrors `src/http`. A route that is not here does not exist yet; see the
 * README for the ones this extension is waiting on.
 */
import type {
  ConnectionSummary,
  Identity,
  LoginSecret,
  LoginSummary,
  VaultSummary,
} from "./views.ts";

export type Method = "GET" | "POST" | "DELETE";

/**
 * One call, and the shape of a successful answer.
 *
 * `Answer` is phantom: it is carried by the type and never at runtime, so
 * that `client.call(routes.websites.list())` knows what it returns without
 * the caller restating it.
 */
export interface Route<Answer> {
  readonly method: Method;
  readonly path: string;
  // `| undefined` spelled out because `exactOptionalPropertyTypes` is on:
  // the key may be absent AND may be present holding nothing, and the
  // builder below passes it through either way.
  readonly body?: Readonly<Record<string, unknown>> | undefined;
  /** Present for the type checker only. Never read. */
  readonly answer?: Answer | undefined;
}

const route = <Answer>(
  method: Method,
  path: string,
  body?: Readonly<Record<string, unknown>>,
): Route<Answer> => ({ method, path, body });

export const routes = {
  apps: {
    /** What this application is and may do. Needs no permission. */
    me: () => route<Identity>("GET", "/v1/apps/me"),
  },

  vaults: {
    /** The vaults, by label. Needs `vaults.list`. */
    list: () => route<{ vaults: VaultSummary[] }>("GET", "/v1/vaults"),
    /**
     * Closes the vault.
     *
     * Needs no permission, and that is deliberate on OpenPtl's side: a
     * client that decides to close the vault is being careful, not nosy.
     * There is no route the other way — see `errors.ts`.
     */
    lock: () => route<{ locked: boolean }>("POST", "/v1/vaults/lock"),
  },

  websites: {
    /** The logins, without passwords. Needs `websites.list`. */
    list: () => route<{ logins: LoginSummary[] }>("GET", "/v1/websites"),
    /** The password of one login. Needs `websites.fill`. */
    secret: (id: string) =>
      route<LoginSecret>("GET", `/v1/websites/${encodeURIComponent(id)}/secret`),
  },

  connections: {
    /** Only the servers released to this application. */
    list: () => route<{ connections: ConnectionSummary[] }>("GET", "/v1/connections"),
    /**
     * Opens a connection — and always answers `waiting_for_person`.
     *
     * Not a placeholder: opening a server is the moment a stored credential
     * is used in the person's name, so it is confirmed in the OpenPtl
     * window whatever this extension holds.
     */
    connect: (id: string) =>
      route<never>("POST", `/v1/connections/${encodeURIComponent(id)}/connect`),
  },
} as const;
