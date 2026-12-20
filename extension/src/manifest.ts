/**
 * The manifest, as data.
 *
 * It lives in TypeScript and not in a hand-written `manifest.json` so that
 * every permission can carry the reason it is here, next to it. A permission
 * list with no reasons is how an extension ends up asking for the web and
 * the clipboard because a file that no longer exists once needed them.
 *
 * The build writes `dist/manifest.json` from this.
 */

/**
 * The few sentences the BROWSER reads itself — the extension's description
 * and its shortcut descriptions — as message name to English sentence.
 *
 * They cannot go through `t()`: the browser reads the manifest before any
 * of our code runs, and it picks the language by its own rule (the browser's
 * UI language, not the preference stored here). So the manifest points at
 * `__MSG_name__` and the build writes `_locales/<lang>/messages.json` from
 * these sentences and from `lang/pt-BR.json`.
 */
export const MANIFEST_TEXT: Record<string, string> = {
  description: "Fills logins stored in the OpenPtl vault.",
  command_fill: "Fill the site's login",
  command_generate_password: "Generate and copy a password",
  command_lock: "Lock the vault",
};

/** Kept in step with `package.json`; the store reads this one. */
const VERSION = "0.0.2";

/**
 * Access to pages, asked for at RUNTIME and not at install.
 *
 * This is the one that matters. Asking for every http and https address in
 * the manifest means the browser demands "read and change all your data on
 * all websites" before the person has seen the extension do anything, and
 * stores flag it. As an optional permission the extension installs quiet,
 * works for the popup and for copying, and asks for the pages only when the
 * person turns on filling — with a button, in a click, which is the only way
 * a browser accepts the request anyway.
 *
 * The code for that already existed: the notice and `permissions.request`
 * were written for a permission the manifest was taking by force.
 */
export const ALL_SITES = ["https://*/*", "http://*/*"] as const;

export const manifest = {
  manifest_version: 3,
  name: "OpenPtl",
  version: VERSION,
  default_locale: "en",
  description: "__MSG_description__",

  permissions: [
    // The bridge to the application. Without it there is no vault at all.
    "nativeMessaging",
    // Pairing key, preferences and per-tab state. No secret is ever stored.
    "storage",
    // The page the person is looking at, when they ask to fill it. Narrower
    // than host access: it lasts for that tab and that gesture.
    "activeTab",
    // Injecting the fill into the page, and registering the content script
    // only after access to the pages has been granted.
    "scripting",
    // "Fill login" and "Generate password" on the right-click menu.
    "contextMenus",
    // The timer that wipes a copied password from the clipboard.
    "alarms",
    // A service worker has no DOM, and `navigator.clipboard` needs one. The
    // offscreen document exists for that single call.
    "offscreen",
    // Writing the password, and reading it back before wiping — so that a
    // wipe never destroys something the person copied themselves afterwards.
    "clipboardWrite",
    "clipboardRead",
  ],

  // Not `host_permissions`: see ALL_SITES above.
  optional_host_permissions: [...ALL_SITES],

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
    fill: {
      suggested_key: { default: "Alt+Shift+L" },
      description: "__MSG_command_fill__",
    },
    generate_password: {
      suggested_key: { default: "Alt+Shift+G" },
      description: "__MSG_command_generate_password__",
    },
    lock: { description: "__MSG_command_lock__" },
  },

  browser_specific_settings: {
    gecko: {
      id: "openptl@urubucode.github.io",
      strict_min_version: "140.0",
      data_collection_permissions: { required: ["none"] },
    },
  },

  minimum_chrome_version: "126",

  // The published key, so the extension id stays the same across builds —
  // the application recognizes a paired extension by its own key, but the
  // browser's native messaging host manifest names this id.
  key: "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAt37ckHYuCUSW9wr8XJjqAvrswDO3cY8WKUTMPWYVCj18VJ2QzTFAGurrGlFpu+56aUvbvOvhjiuuSHMZ/94jt9aDWmmI2AndsBJ7RmvfYbCtuIw+8iMwsPjwC/zA0OSmCxjLalmhNDuvT9cHlXzh+h44H7bneO3Gef7hVm0J1g6f7rQg6timIawo4H0/JPoBJ2nhbtaq66R2qDamPIdL+txDMMghErLmLUClRU0ERb/VWP6qnylCidvUsmYCtMec8+fqikUMVU0qA0HKEYzNlhY0o3a2w3H71ifHq1XTU/4InulQEq03hVIseoJalLdiq5bbkM6EO0fVGIafY+3PbQIDAQAB",
} as const;
