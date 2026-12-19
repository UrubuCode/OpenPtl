/**
 * The background: wakes only when there is something to do, and keeps no
 * state of its own. Everything it needs survives in `storage.session`,
 * because a service worker is stopped between events.
 */
import { watchAlarms } from "./clipboard.ts";
import { watchPages } from "./pages.ts";
import { watchQuickActions } from "./quick.ts";

watchAlarms();
watchQuickActions();
watchPages();
