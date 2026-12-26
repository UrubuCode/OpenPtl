/**
 * The vault's state, as this extension can see it.
 *
 * There is no `unlock` here, and there will not be one: the master password
 * does not cross an application, and OpenPtl serves no route that opens the
 * vault. When it is closed, the only honest thing an extension can do is
 * say so and point at the OpenPtl window. `errors.ts` carries the code.
 */
import { call } from "../../link/index.ts";
import { routes, type VaultSummary } from "../../protocol/index.ts";

/** The vaults, by label. Needs `vaults.list`. */
export async function vaults(): Promise<readonly VaultSummary[]> {
  const { vaults } = await call(routes.vaults.list());
  return vaults;
}

/**
 * Closes the vault.
 *
 * Needs no permission, by OpenPtl's decision: a client that closes the
 * vault is taking something away from itself.
 */
export async function lock(): Promise<void> {
  await call(routes.vaults.lock());
}
