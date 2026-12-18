// Geração de senha, sem tela: só `crypto.getRandomValues`.

const SETS = {
  upper: "ABCDEFGHIJKLMNOPQRSTUVWXYZ",
  lower: "abcdefghijklmnopqrstuvwxyz",
  digits: "0123456789",
  symbols: "!@#$%&*?",
};
const LOOKALIKE = /[Il1O0o]/g;

/** Inteiro de 0 a `limit - 1` sem viés: descarta a sobra do módulo. */
function below(limit) {
  const ceiling = 2 ** 32 - (2 ** 32 % limit);
  const [value] = crypto.getRandomValues(new Uint32Array(1));
  return value < ceiling ? value % limit : below(limit);
}

const pick = (set) => set[below(set.length)];

/** Pelo menos um caractere de cada grupo escolhido. */
export function generate(options) {
  const sets = Object.keys(SETS)
    .filter((name) => options[name])
    .map((name) => (options.clear ? SETS[name].replace(LOOKALIKE, "") : SETS[name]));
  if (!sets.length) throw new Error("Escolha ao menos um tipo de caractere.");

  const all = sets.join("");
  const chars = sets.map(pick);
  while (chars.length < options.length) chars.push(pick(all));
  // Embaralha: senão os primeiros seriam sempre um de cada grupo, em ordem.
  for (let i = chars.length - 1; i > 0; i--) {
    const j = below(i + 1);
    [chars[i], chars[j]] = [chars[j], chars[i]];
  }
  return { password: chars.join(""), bits: Math.floor(options.length * Math.log2(all.length)) };
}
