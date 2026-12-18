import { generate } from "./password.js";
import { $, copy, recall, remember } from "./ui.js";

const form = $("options");
const TYPES = ["upper", "lower", "digits", "symbols"];
let current = "";

function read() {
  const options = { length: form.length.valueAsNumber, clear: form.clear.checked };
  for (const name of TYPES) options[name] = form[name].checked;
  return options;
}

function strength(bits) {
  if (bits < 60) return ["weak", "Fraca: aumente o tamanho"];
  if (bits < 90) return ["ok", "Boa"];
  return ["strong", "Muito forte"];
}

function render() {
  const options = read();
  const { password, bits } = generate(options);
  current = password;
  $("password").replaceChildren(
    ...[...password].map((char) => {
      const span = document.createElement("span");
      span.textContent = char;
      if (/\d/.test(char)) span.className = "digit";
      else if (/[^a-z]/i.test(char)) span.className = "symbol";
      return span;
    }),
  );
  const [level, text] = strength(bits);
  $("strength").dataset.level = level;
  $("strength").firstElementChild.style.width = `${Math.min(100, (bits / 128) * 100)}%`;
  $("strength-text").textContent = text;
  $("length-text").textContent = options.length;
}

export function startGenerator() {
  const saved = recall("generator");
  if (saved) {
    form.length.value = saved.length;
    for (const name of [...TYPES, "clear"]) form[name].checked = saved[name];
  }
  form.addEventListener("input", (event) => {
    // Nunca fica sem nenhum tipo: o último não desliga.
    if (!TYPES.some((name) => form[name].checked)) event.target.checked = true;
    render();
    remember("generator", read());
  });
  form.addEventListener("submit", (event) => event.preventDefault());
  $("again").addEventListener("click", render);
  $("copy").addEventListener("click", () => copy(current, "Senha copiada."));
  render();
}
