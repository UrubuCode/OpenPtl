import { generate } from "./password.js";
import { pref, setPref } from "./prefs.js";
import { $, copyPassword, paintPassword } from "./ui.js";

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
  paintPassword($("password"), password);
  const [level, text] = strength(bits);
  $("strength").dataset.level = level;
  $("strength").firstElementChild.style.width = `${Math.min(100, (bits / 128) * 100)}%`;
  $("strength-text").textContent = text;
  $("length-text").textContent = options.length;
}

export function startGenerator() {
  const saved = pref("generator");
  form.length.value = saved.length;
  for (const name of [...TYPES, "clear"]) form[name].checked = saved[name];
  form.addEventListener("input", (event) => {
    // Nunca fica sem nenhum tipo: o último não desliga.
    if (!TYPES.some((name) => form[name].checked)) event.target.checked = true;
    render();
    setPref("generator", read());
  });
  form.addEventListener("submit", (event) => event.preventDefault());
  $("again").addEventListener("click", render);
  $("copy").addEventListener("click", () => copyPassword(current));
  render();
}
