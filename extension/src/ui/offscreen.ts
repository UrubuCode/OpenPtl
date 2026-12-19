/**
 * Chrome only: an invisible page that opens to touch the clipboard at the
 * background's request, and closes right after.
 */
import { api } from "../browser.ts";
import { matches } from "../background/clipboard.ts";

const box = document.querySelector("textarea");

/**
 * `navigator.clipboard` demands focus, which an invisible page never has.
 * `execCommand` is deprecated and is the only thing that works here.
 */
function read(): string {
  if (!box) return "";
  box.value = "";
  box.focus();
  document.execCommand("paste");
  const text = box.value;
  box.value = "";
  return text;
}

function write(text: string): void {
  document.addEventListener(
    "copy",
    (event) => {
      event.preventDefault();
      event.clipboardData?.setData("text/plain", text);
    },
    { once: true },
  );
  document.execCommand("copy");
}

interface Message {
  tipo?: string;
  texto?: string;
  pending?: { salt: string; hash: string };
}

async function handle(message: Message): Promise<void> {
  if (message.tipo === "copiar") {
    write(message.texto ?? "");
    return;
  }
  // A space and not an empty string: an empty copy is ignored by the
  // platform, and the password would simply stay on the clipboard.
  if (message.pending && (await matches(read(), message.pending))) write(" ");
}

api.runtime.onMessage.addListener((message: Message, _sender, reply) => {
  if (!["copiar", "limpar"].includes(message?.tipo ?? "")) return false;
  handle(message).finally(() => reply(true));
  return true;
});
