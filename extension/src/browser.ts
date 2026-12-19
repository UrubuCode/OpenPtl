/**
 * The one place that knows Chrome from Firefox.
 *
 * Firefox exposes `browser` with promises; Chrome exposes `chrome`, and
 * since MV3 its promise forms are good enough that nothing else here has to
 * care which one answered.
 */
const found = (globalThis as { browser?: typeof chrome }).browser ?? globalThis.chrome;

export const api = found;

/** Narrow helper: `storage.session` is not in every type bundle yet. */
export const sessionStore = (): chrome.storage.StorageArea =>
  (api.storage as unknown as { session: chrome.storage.StorageArea }).session;
