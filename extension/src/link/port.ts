/**
 * One connection to the native bridge.
 *
 * The bridge only relays and is NOT trusted: nothing sensitive crosses it
 * in the clear, not the master password and not the address of the site.
 * That is why the channel above it is encrypted even though both ends are
 * on the same machine.
 *
 * One request at a time, on purpose: the protocol has no way to tell two
 * replies apart beyond the id, and a queue here would be a second place
 * where ordering could go wrong.
 */
import { api } from "../browser.ts";
import { t } from "../lang/index.ts";

const HOST = "app.openptl.host";
const VERSION = 1;

export interface Envelope {
  kind: string;
  [field: string]: unknown;
}

export interface Reply {
  kind: string;
  data?: Record<string, unknown>;
  [field: string]: unknown;
}

interface Waiting {
  resolve: (reply: Reply) => void;
  reject: (error: Error) => void;
}

export interface Port {
  send(message: Envelope): Promise<Reply>;
  close(): void;
}

export function openPort(): Port {
  const port = api.runtime.connectNative(HOST);
  let waiting: Waiting | null = null;

  port.onMessage.addListener((reply: Reply) => waiting?.resolve(reply));
  port.onDisconnect.addListener(() => {
    const reason = api.runtime.lastError?.message;
    waiting?.reject(new Error(reason ?? t("The bridge to OpenPtl closed.")));
  });

  return {
    async send(message) {
      const id = crypto.randomUUID();
      const reply = await new Promise<Reply>((resolve, reject) => {
        waiting = { resolve, reject };
        port.postMessage({ v: VERSION, id, ...message });
      });
      waiting = null;
      // A reply that does not carry our id is not an answer to us. It could
      // be a late one from a connection that was already closed.
      if (reply?.["v"] !== VERSION || reply["id"] !== id) {
        throw new Error(t("Unexpected reply from OpenPtl."));
      }
      return reply;
    },
    close: () => port.disconnect(),
  };
}

/** Opens, runs, and closes even when the action threw. */
export async function withPort<T>(action: (port: Port) => Promise<T>): Promise<T> {
  const port = openPort();
  try {
    return await action(port);
  } finally {
    port.close();
  }
}
