/**
 * Turns a message from the popup into one domain call.
 *
 * Thin by rule: validate, call, map. No origin matching, no permission
 * reasoning and no sentence for a person — those live in `domain/`, in
 * OpenPtl, and in `lang/` respectively. What it does own is the one
 * translation this extension cannot avoid: a `RouteError` into a `refused`
 * answer carrying OpenPtl's own code.
 */
import { released } from "../domain/connections/index.ts";
import { secretOf } from "../domain/logins/index.ts";
import { lock } from "../domain/vault/index.ts";
import { enrol } from "../link/index.ts";
import { ERRORS, RouteError } from "../protocol/index.ts";
import { copySecret, copyText } from "./clipboard.ts";
import type { Answer, Request } from "./messages.ts";
import { overviewFor } from "./overview.ts";
import { activeTab, fillIn } from "./tabs.ts";

/**
 * Answers one request.
 *
 * Never throws: the popup is a screen, and an exception crossing this
 * boundary becomes an empty window with nothing to read. Every failure
 * leaves as `refused` with a code.
 */
export async function answer(request: Request): Promise<Answer> {
  try {
    return await route(request);
  } catch (error) {
    if (error instanceof RouteError) {
      return { type: "refused", code: error.code, scope: error.scope };
    }
    // Not a refusal from OpenPtl: a bug here, or the bridge dying
    // mid-request. Logged in English, reported as transient.
    console.error("openptl: request failed", error);
    return { type: "refused", code: ERRORS.notReady };
  }
}

async function route(request: Request): Promise<Answer> {
  switch (request.type) {
    case "overview": {
      const tab = await activeTab();
      return { type: "overview", overview: await overviewFor(tab?.url) };
    }

    case "enrol":
      return { type: "enrol", result: await enrol(request.code) };

    case "fill": {
      const tab = await activeTab();
      if (!tab?.id) return { type: "fill", filled: false };
      const secret = await secretOf(request.id);
      return { type: "fill", filled: await fillIn(tab.id, secret.username, secret.password) };
    }

    case "copyText": {
      // No route call at all: the text came from the overview, which
      // `websites.list` already answered. Copying a user name must not
      // cost a password.
      await copyText(request.text);
      return { type: "copyText" };
    }

    case "copyPassword": {
      const secret = await secretOf(request.id);
      await copySecret(secret.password);
      return { type: "copyPassword", copied: true };
    }

    case "lock":
      await lock();
      return { type: "lock" };

    case "connections":
      return { type: "connections", connections: await released() };
  }
}
