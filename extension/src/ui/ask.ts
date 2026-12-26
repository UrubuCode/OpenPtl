/**
 * Asking the service worker, typed.
 *
 * The popup never talks to OpenPtl: it talks to the service worker, which
 * owns the channel. The reason is lifetime — a popup is destroyed the
 * instant it loses focus, and a native port dying mid-request would leave a
 * half-finished handshake behind.
 */
import { api } from "../browser.ts";
import type { Answer, Request } from "../background/messages.ts";

/** Sends one request and waits for the answer of the same type. */
export async function ask<T extends Request["type"]>(
  request: Extract<Request, { type: T }>,
): Promise<Extract<Answer, { type: T }> | Extract<Answer, { type: "refused" }>> {
  const answer = (await api.runtime.sendMessage(request)) as Answer;
  if (answer.type === "refused" || answer.type === request.type) {
    return answer as Extract<Answer, { type: T }> | Extract<Answer, { type: "refused" }>;
  }
  // The worker answered a different request. There is no id to match on, so
  // this cannot be recovered from — it is reported rather than guessed at.
  throw new Error(`openptl: expected ${request.type}, got ${answer.type}`);
}
