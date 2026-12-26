/**
 * The typed client. Everything above `link/` calls OpenPtl through here.
 *
 * Two jobs and no third: turn a `Route` into a sealed message, and turn a
 * status into either a value or a `RouteError`. No domain rule, no caching,
 * no user-facing sentence — those belong to `domain/` and `lang/`.
 */
import { ERRORS, RouteError, type Route } from "../protocol/index.ts";
import { withSession } from "./session.ts";

/** What OpenPtl answers a route call: `{ status, body }`. */
interface CallReply {
  status: number;
  body: Record<string, unknown>;
}

/**
 * Calls one route.
 *
 * @throws RouteError for any status outside 2xx, including the ones that
 * are an ordinary part of the flow — a locked vault and a key that is not
 * enrolled are refusals, not failures, and the caller recognizes them with
 * `isLocked` and `needsEnrolment`.
 */
export async function call<Answer>(route: Route<Answer>): Promise<Answer> {
  const reply = await withSession<CallReply>(
    async (session) => {
      const answer = await session.exchange({
        kind: "call",
        method: route.method,
        path: route.path,
        ...(route.body ? { body: route.body } : {}),
      });
      if (answer.kind !== "call") {
        // The channel answered something that is not a route reply: OpenPtl
        // refused the frame itself. Reported as transient because retrying
        // after a reconnect is the only thing that ever fixes it.
        return { status: 503, body: { error: ERRORS.notReady } };
      }
      return answer.data as unknown as CallReply;
    },
    () => ({ status: 503, body: { error: ERRORS.notReady } }),
  );

  if (reply.status < 200 || reply.status >= 300) {
    const code = String(reply.body?.["error"] ?? ERRORS.notReady);
    const scope = reply.body?.["scope"];
    throw new RouteError(reply.status, code, typeof scope === "string" ? scope : undefined);
  }
  return reply.body as Answer;
}

/** What `enrol` can answer. */
export type Enrolment =
  | { readonly outcome: "enrolled"; readonly label: string; readonly scopes: readonly string[] }
  | { readonly outcome: "invalid_code" }
  | { readonly outcome: "vault_locked" }
  | { readonly outcome: "unavailable" };

/**
 * Spends an enrolment code, binding this extension's key to the entry the
 * person prepared in the OpenPtl window.
 *
 * Never throws for a bad code: mistyping sixteen characters is the normal
 * case, and the answer says which of the three refusals it was so the popup
 * can tell the person to unlock rather than to retype something correct.
 */
export async function enrol(code: string): Promise<Enrolment> {
  return withSession<Enrolment>(
    async (session) => {
      const answer = await session.exchange({ kind: "enrol", code });
      if (answer.kind === "enrolled") {
        return {
          outcome: "enrolled",
          label: String(answer.data?.["label"] ?? ""),
          scopes: (answer.data?.["scopes"] as string[] | undefined) ?? [],
        };
      }
      return answer.data?.["error"] === ERRORS.vaultLocked
        ? { outcome: "vault_locked" }
        : { outcome: "invalid_code" };
    },
    () => ({ outcome: "unavailable" }),
  );
}
