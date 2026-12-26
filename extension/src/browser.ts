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

/**
 * The two APIs the type bundles do not carry yet.
 *
 * Declared once, here, with the shape the browser actually has. The
 * alternative is an `as unknown as { ... }` at each call site, which is the
 * same cast written four times and unchecked in all four — and when the
 * bundle catches up, four places to find instead of one.
 */
interface OffscreenApi {
  createDocument(options: {
    url: string;
    reasons: string[];
    justification: string;
  }): Promise<void>;
  closeDocument(): Promise<void>;
}

/** Chrome only: a service worker has no page, and no page means no clipboard. */
export const offscreen = (): OffscreenApi | null =>
  (api as unknown as { offscreen?: OffscreenApi }).offscreen ?? null;
