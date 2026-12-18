// Só no Chrome: o fundo dele não tem página, e sem página não há área de
// transferência. Esta, invisível, abre para limpar e fecha em seguida.

import { api } from "./api.js";
import { matches } from "./clipboard.js";

const box = document.querySelector("textarea");

// `navigator.clipboard` exige foco, que uma página invisível nunca tem.
function read() {
  box.value = "";
  box.focus();
  document.execCommand("paste");
  const text = box.value;
  box.value = "";
  return text;
}

function clear() {
  document.addEventListener(
    "copy",
    (event) => {
      event.preventDefault();
      // Vazio seria ignorado, e a senha continuaria lá.
      event.clipboardData.setData("text/plain", " ");
    },
    { once: true },
  );
  document.execCommand("copy");
}

api.runtime.onMessage.addListener((message, _sender, reply) => {
  if (message?.tipo !== "limpar") return false;
  matches(read(), message.pending)
    .then((ours) => ours && clear())
    .finally(() => reply(true));
  return true;
});
