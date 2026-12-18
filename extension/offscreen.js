// Só no Chrome: página invisível que abre para mexer na área de transferência a
// pedido do fundo, e fecha em seguida.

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

function write(text) {
  document.addEventListener(
    "copy",
    (event) => {
      event.preventDefault();
      event.clipboardData.setData("text/plain", text);
    },
    { once: true },
  );
  document.execCommand("copy");
}

async function handle(message) {
  if (message.tipo === "copiar") write(message.texto);
  // Vazio seria ignorado, e a senha continuaria lá.
  else if (await matches(read(), message.pending)) write(" ");
}

api.runtime.onMessage.addListener((message, _sender, reply) => {
  if (!["copiar", "limpar"].includes(message?.tipo)) return false;
  handle(message).finally(() => reply(true));
  return true;
});
