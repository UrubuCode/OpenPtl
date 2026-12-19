/**
 * The two kinds of "no" the vault gives.
 *
 * They are separate types because the screens do opposite things with
 * them: `NotReady` means stop and show the unlock or pairing screen, while
 * `Problem` means this one login did not work and the rest of the session
 * is fine. Collapsing them into one error made the popup throw the person
 * back to the unlock screen over a login that had been deleted.
 */

export class NotReady extends Error {
  readonly state: string;
  readonly data: Record<string, unknown>;

  constructor(state: string, data: Record<string, unknown> = {}) {
    super(`OpenPtl: ${state}`);
    this.name = "NotReady";
    this.state = state;
    this.data = data;
  }
}

export class Problem extends Error {
  constructor(message: string) {
    super(message);
    this.name = "Problem";
  }
}
