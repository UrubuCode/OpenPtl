/**
 * Translating the static text of a page.
 *
 * `popup.html` carries the English sentence as its text AND as a
 * `data-i18n` attribute, so the page is readable before any script runs and
 * the attribute is the key that survives a translation. Attributes the
 * person reads (`title`, `aria-label`, `placeholder`) use
 * `data-i18n-title`, `data-i18n-aria-label` and `data-i18n-placeholder`.
 */
import { inForce, t } from "./index.ts";

const ATTRIBUTES = ["title", "aria-label", "placeholder"] as const;

/** Sets the sentence on the element's own text, leaving its children alone. */
function setOwnText(element: HTMLElement, text: string): void {
  if (!element.children.length) {
    element.textContent = text;
    return;
  }
  // Mixed content, such as a label wrapping an input: only the first piece
  // of text is the sentence, and the whitespace around it stays.
  for (const node of element.childNodes) {
    if (node.nodeType === Node.TEXT_NODE && node.nodeValue?.trim()) {
      node.nodeValue = node.nodeValue.replace(node.nodeValue.trim(), () => text);
      return;
    }
  }
}

/** Translates `root` and everything under it, templates included. */
export function translateTree(root: ParentNode): void {
  for (const element of root.querySelectorAll<HTMLElement>("[data-i18n]")) {
    setOwnText(element, t(element.dataset["i18n"]!));
  }
  for (const attribute of ATTRIBUTES) {
    const marker = `data-i18n-${attribute}`;
    for (const element of root.querySelectorAll<HTMLElement>(`[${marker}]`)) {
      element.setAttribute(attribute, t(element.getAttribute(marker)!));
    }
  }
  for (const template of root.querySelectorAll("template")) translateTree(template.content);
}

/** Translates the document and sets its `lang` from the language in force. */
export function translateDocument(): void {
  document.documentElement.lang = inForce();
  translateTree(document);
}
