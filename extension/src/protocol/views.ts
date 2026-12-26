/**
 * What the routes answer, as the shapes this extension consumes.
 *
 * Every field here exists in `src/http`; nothing is invented. Where OpenPtl
 * omits something the omission is the contract and is written down, because
 * the alternative is a reader assuming the field is simply missing from the
 * answer and adding a request for it.
 */

/** One site login, as `GET /v1/websites` lists it. */
export interface LoginSummary {
  readonly id: string;
  readonly title: string;
  readonly username: string;
  /** The addresses this login belongs to, as stored. */
  readonly sites: readonly string[];
  /**
   * Whether a one-time code exists — never the seed.
   *
   * The seed is a permanent secret: handing it over once is handing over
   * every future code, so no route serves it and this extension cannot
   * generate codes. It can only say that OpenPtl has one.
   */
  readonly has_code: boolean;
}

/** The password of one login, as `GET /v1/websites/:id/secret` answers it. */
export interface LoginSecret {
  readonly username: string;
  readonly password: string;
}

/** One vault, as `GET /v1/vaults` lists it. */
export interface VaultSummary {
  readonly id: string;
  readonly label: string;
}

/** One connection released to this application. */
export interface ConnectionSummary {
  readonly id: string;
  readonly name: string;
}

/** What this application is, as `GET /v1/apps/me` answers it. */
export interface Identity {
  readonly label: string;
  readonly kind: string;
  readonly scopes: readonly string[];
  readonly servers: readonly {
    readonly connection: string;
    readonly ask_every_command: boolean;
  }[];
}
