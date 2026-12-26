/**
 * The manifest, as data.
 *
 * It lives in TypeScript and not in a hand-written `manifest.json` so that
 * every permission carries the reason it is here, next to it. A list with no
 * reasons is how an extension ends up asking for the web and the clipboard
 * because a file that no longer exists once needed them — and a reviewer
 * reading the list has no way to tell which of the two it is looking at.
 *
 * The build writes `dist/manifest.json` from this.
 *
 * # What this extension deliberately does not ask for
 *
 * - **No `host_permissions`.** Access to pages is optional and requested at
 *   runtime; see `OPTIONAL_SITES`.
 * - **No `content_scripts`.** Nothing of ours stands in a page waiting. The
 *   fill is injected for one gesture, into one tab, through `activeTab`.
 * - **No `contextMenus`, no `tabs`.** The popup reads the active tab through
 *   `activeTab`, which is granted by the click that opened it.
 * - **No remote code and no `unsafe-eval`.** Everything is bundled; the fill
 *   is passed as a function to `scripting.executeScript`, never as a string
 *   to be compiled in the page.
 */

/**
 * The few sentences the BROWSER reads itself, as message name to English.
 *
 * They cannot go through `t()`: the browser reads the manifest before any of
 * our code runs, and picks the language by its own rule — the browser's UI
 * language, not the preference stored here. So the manifest points at
 * `__MSG_name__` and the build writes `_locales/<lang>/messages.json` from
 * these sentences and from the catalogues.
 */
export const MANIFEST_TEXT: Record<string, string> = {
  description: "Fills logins kept in the OpenPtl vault. The vault stays in OpenPtl.",
  command_fill: "Fill this site's login",
  command_lock: "Close the OpenPtl vault",
};

/** Kept in step with `package.json`; the store reads this one. */
const VERSION = "0.1.0";

/**
 * Access to pages, asked for at RUNTIME and not at install.
 *
 * This is the one that matters. Asking for every http and https address in
 * the manifest makes the browser demand "read and change all your data on
 * all websites" before the person has seen the extension do anything, and
 * stores flag it. As an optional permission the extension installs quiet and
 * the popup still lists and copies; the pages are asked for only when the
 * person first fills something — from a click, which is the only way a
 * browser accepts the request anyway.
 */
export const OPTIONAL_SITES = ["https://*/*", "http://*/*"] as const;

export const manifest = {
  manifest_version: 3,
  name: "OpenPtl",
  version: VERSION,
  default_locale: "en",
  description: "__MSG_description__",

  permissions: [
    // The bridge to the application. Without it there is no vault at all,
    // and this extension has nothing to show.
    "nativeMessaging",
    // This extension's own key pair lives in IndexedDB, not here. What is
    // here is the language preference and the clipboard's pending digest —
    // never a password, and never the key.
    "storage",
    // The page the person is looking at, for the gesture they just made.
    // Narrower than host access in both directions: one tab, and only until
    // they navigate.
    "activeTab",
    // Injecting the fill into that tab. Paired with `activeTab`, this is
    // what replaces a content script standing in every page.
    "scripting",
    // The timer that wipes a copied password from the clipboard.
    "alarms",
    // A service worker has no DOM, and the clipboard needs one. The
    // offscreen document exists for that single call and is closed after it.
    "offscreen",
    // Writing the password — and reading it back before wiping, so that the
    // wipe never destroys something the person copied themselves in the
    // meantime. `clipboardRead` is here for that check and nothing else.
    "clipboardWrite",
    "clipboardRead",
  ],

  // Not `host_permissions`: see OPTIONAL_SITES above.
  optional_host_permissions: [...OPTIONAL_SITES],

  background: {
    // Chrome reads `service_worker`, Firefox reads `scripts`. Both point at
    // the same bundle.
    service_worker: "background.js",
    scripts: ["background.js"],
    type: "module",
  },

  action: {
    default_icon: { "16": "icons/16.png", "32": "icons/32.png" },
    default_title: "OpenPtl",
    default_popup: "popup.html",
  },

  icons: {
    "16": "icons/16.png",
    "32": "icons/32.png",
    "48": "icons/48.png",
    "128": "icons/128.png",
  },

  commands: {
    _execute_action: { suggested_key: { default: "Alt+Shift+O" } },
    lock: { description: "__MSG_command_lock__" },
  },

  /**
   * Spelled out even though it matches the default.
   *
   * A reviewer should not have to know what the default is, and an
   * accidental loosening later shows up as a change to this line rather
   * than as nothing at all.
   */
  content_security_policy: {
    extension_pages: "script-src 'self'; object-src 'self'",
  },

  browser_specific_settings: {
    gecko: {
      id: "openptl@urubucode.github.io",
      strict_min_version: "140.0",
      // Nothing is collected, and Firefox makes that a declaration rather
      // than a promise in a privacy policy nobody opens.
      data_collection_permissions: { required: ["none"] },
    },
  },

  minimum_chrome_version: "126",

  // The published key, so the extension id stays the same across builds.
  // OpenPtl recognizes this extension by the key in IndexedDB and not by
  // this one; what needs the id to be stable is the browser's own native
  // messaging host manifest, which names it.
  key: "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAt37ckHYuCUSW9wr8XJjqAvrswDO3cY8WKUTMPWYVCj18VJ2QzTFAGurrGlFpu+56aUvbvOvhjiuuSHMZ/94jt9aDWmmI2AndsBJ7RmvfYbCtuIw+8iMwsPjwC/zA0OSmCxjLalmhNDuvT9cHlXzh+h44H7bneO3Gef7hVm0J1g6f7rQg6timIawo4H0/JPoBJ2nhbtaq66R2qDamPIdL+txDMMghErLmLUClRU0ERb/VWP6qnylCidvUsmYCtMec8+fqikUMVU0qA0HKEYzNlhY0o3a2w3H71ifHq1XTU/4InulQEq03hVIseoJalLdiq5bbkM6EO0fVGIafY+3PbQIDAQAB",
} as const;
