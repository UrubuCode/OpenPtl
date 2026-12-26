/**
 * The contract with OpenPtl. Re-export only — no logic lives here.
 *
 * Everything above this folder talks to OpenPtl through these types and
 * never builds a request by hand. That is the rule that keeps the paths,
 * the scope ids and the error codes in one place each, and it is also what
 * makes the contract readable on its own: a person asking "what can this
 * extension do?" reads `routes.ts` and is done.
 */
export { ERRORS, RouteError, type ErrorCode } from "./errors.ts";
export { ESSENTIAL, SCOPES, type Scope } from "./scopes.ts";
export { routes, type Method, type Route } from "./routes.ts";
export type {
  ConnectionSummary,
  Identity,
  LoginSecret,
  LoginSummary,
  VaultSummary,
} from "./views.ts";
