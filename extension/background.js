// Fundo: só acorda quando há algo a fazer e não guarda estado.

import { watchAlarms } from "./clipboard.js";
import { watchPages } from "./pages.js";
import { watchQuickActions } from "./quick.js";

watchAlarms();
watchQuickActions();
watchPages();
