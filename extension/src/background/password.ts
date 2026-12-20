/**
 * Password generation, with no screen: only `crypto.getRandomValues`.
 */
import { t } from "../lang/index.ts";

const SETS: Record<string, string> = {
  upper: "ABCDEFGHIJKLMNOPQRSTUVWXYZ",
  lower: "abcdefghijklmnopqrstuvwxyz",
  digits: "0123456789",
  symbols: "!@#$%&*?",
};

const LOOKALIKE = /[Il1O0o]/g;

/**
 * An integer below `limit`, without bias.
 *
 * Plain `% limit` favours the low end whenever the range does not divide
 * evenly, and for a password that is a real loss of entropy rather than a
 * theoretical one. The leftover is discarded and the draw repeated.
 */
function below(limit: number): number {
  const ceiling = 2 ** 32 - (2 ** 32 % limit);
  const [value] = crypto.getRandomValues(new Uint32Array(1));
  return value! < ceiling ? value! % limit : below(limit);
}

const pick = (set: string): string => set[below(set.length)]!;

export interface Generated {
  password: string;
  /** Rounded down, so the number never flatters the password. */
  bits: number;
}

export interface GenerateOptions {
  length: number;
  upper?: boolean;
  lower?: boolean;
  digits?: boolean;
  symbols?: boolean;
  clear?: boolean;
}

/** At least one character from every chosen group. */
export function generate(options: GenerateOptions): Generated {
  const sets = Object.keys(SETS)
    .filter((name) => options[name as keyof GenerateOptions])
    .map((name) => (options.clear ? SETS[name]!.replace(LOOKALIKE, "") : SETS[name]!));
  if (!sets.length) throw new Error(t("Choose at least one character type."));

  const all = sets.join("");
  const chars = sets.map(pick);
  while (chars.length < options.length) chars.push(pick(all));

  // Shuffle: otherwise the first characters would always be one from each
  // group, in order, which is a pattern an attacker can assume.
  for (let i = chars.length - 1; i > 0; i--) {
    const j = below(i + 1);
    [chars[i], chars[j]] = [chars[j]!, chars[i]!];
  }

  return {
    password: chars.join(""),
    bits: Math.floor(options.length * Math.log2(all.length)),
  };
}
