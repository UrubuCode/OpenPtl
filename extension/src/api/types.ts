/**
 * What the vault sends back.
 *
 * These are the shapes the application actually produces; they are declared
 * here so that a field renamed on the Rust side becomes a type error in one
 * place instead of `undefined` in four screens.
 */

/** Summary of one login. Never a password: lists carry no secret. */
export interface LoginSummary {
  item: string;
  title: string;
  username: string;
  sites?: string[];
  has_code?: boolean;
  favorite?: boolean;
}

export interface Secret {
  username: string;
  password: string;
  code?: string | null;
}

export interface Code {
  code: string;
  /** Seconds left before it rolls over. */
  seconds_left?: number;
}

export interface VaultState {
  state: "ready" | "locked" | "not_paired" | string;
  attempts?: number;
  attempts_left?: number;
}

export type Comparison = "same" | "new" | "changed";

export interface CompareResult {
  result: Comparison;
  item?: string;
  title?: string;
}
