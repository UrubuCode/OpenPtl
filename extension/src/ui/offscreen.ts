/**
 * Chrome only: an invisible page that opens to touch the clipboard at the
 * service worker's request, and closes right after.
 *
 * A service worker has no document, and no document means no clipboard. The
 * page exists for the length of one copy, which is also what keeps it from
 * showing up as a permanent entry in the browser's task manager.
 */
import { api } from "../browser.ts";
import { isOurs } from "../background/clipboard.ts";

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
  kind?: string;
  text?: string;
  pending?: { salt: string; hash: string };
}

async function handle(message: Message): Promise<void> {
  if (message.kind === "copy") {
    write(message.text ?? "");
    return;
  }
  // A space and not an empty string: an empty copy is ignored by the
  // platform, and the password would simply stay on the clipboard.
  if (message.pending && (await isOurs(read(), message.pending))) write(" ");
}

api.runtime.onMessage.addListener((message: Message, _sender, reply) => {
  if (!["copy", "wipe"].includes(message?.kind ?? "")) return false;
  void handle(message).finally(() => reply(true));
  return true;
});
