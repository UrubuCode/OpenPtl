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
  titulo: string;
  usuario: string;
  sites?: string[];
  tem_codigo?: boolean;
  favorito?: boolean;
}

export interface Secret {
  usuario: string;
  senha: string;
  codigo?: string | null;
}

export interface Code {
  codigo: string;
  /** Seconds left before it rolls over. */
  restante?: number;
}

export interface VaultState {
  estado: "pronto" | "trancado" | "nao_pareado" | string;
  tentativas?: number;
  restantes?: number;
}

export type Comparison = "igual" | "novo" | "mudou";

export interface CompareResult {
  resultado: Comparison;
  item?: string;
  titulo?: string;
}
