/**
 * The password generator screen.
 */
import { clearHistory, generatedHistory, rememberGenerated } from "../background/memory.ts";
import { generate, type GenerateOptions } from "../background/password.ts";
import { inForce, t } from "../lang/index.ts";
import { pref, setPref } from "../background/prefs.ts";
import { $, copyPassword, paintPassword, passwordRow } from "./dom.ts";

const TYPES = ["upper", "lower", "digits", "symbols"] as const;

let current = "";

function form(): HTMLFormElement {
  return $<HTMLFormElement>("options");
}

const box = (name: string): HTMLInputElement =>
  form().elements.namedItem(name) as HTMLInputElement;

function read(): GenerateOptions & { length: number; clear: boolean } {
  const options = {
    length: box("length").valueAsNumber,
    clear: box("clear").checked,
  } as GenerateOptions & { length: number; clear: boolean };
  for (const name of TYPES) options[name] = box(name).checked;
  return options;
}

/**
 * The reading, in words.
 *
 * Thresholds and not a number: "87 bits" means nothing to most people, and
 * the only decision the screen is asking for is whether to make it longer.
 */
function strength(bits: number): [string, string] {
  if (bits < 60) return ["weak", t("Weak: make it longer")];
  if (bits < 90) return ["ok", t("Good")];
  return ["strong", t("Very strong")];
}

function render(): void {
  const options = read();
  const { password, bits } = generate(options);
  current = password;
  paintPassword($("password"), password);

  const [level, text] = strength(bits);
  $("strength").dataset["level"] = level;
  ($("strength").firstElementChild as HTMLElement).style.width = `${Math.min(
    100,
    (bits / 128) * 100,
  )}%`;
  $("strength-text").textContent = text;
  $("length-text").textContent = String(options.length);
}

async function showHistory(): Promise<void> {
  const entries = await generatedHistory();
  $("history").hidden = !entries.length;
  $("history-list").replaceChildren(
    ...entries.map(({ password, at }) =>
      passwordRow(new Date(at).toLocaleTimeString(inForce(), { timeStyle: "short" }), password),
    ),
  );
}

export function startGenerator(): void {
  const saved = pref("generator");
  box("length").value = String(saved.length);
  for (const name of [...TYPES, "clear"] as const) {
    box(name).checked = saved[name];
  }

  form().addEventListener("input", (event) => {
    // Never left with no character type: the last one does not switch off.
    if (!TYPES.some((name) => box(name).checked)) {
      (event.target as HTMLInputElement).checked = true;
    }
    render();
    void setPref("generator", read() as never);
  });
  form().addEventListener("submit", (event) => event.preventDefault());

  $("again").addEventListener("click", render);
  $("copy").addEventListener("click", async () => {
    await rememberGenerated(current);
    await copyPassword(current);
    await showHistory();
  });
  $("history-clear").addEventListener("click", () => void clearHistory().then(showHistory));
  document
    .querySelector("nav [data-tab=generator]")!
    .addEventListener("click", () => void showHistory());
  render();
}
