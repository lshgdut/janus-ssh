/**
 * Remembers whether the user last drove the UI with the keyboard or a
 * pointer. Pressing a key that *moves focus* (Tab, arrows, Home/End, Page
 * Up/Down) puts `data-keyboard` on `<html>`; a pointer press removes it.
 * Enter, Space and Escape do not count — typing in a field and pressing
 * Enter must not make the next click draw a focus ring.
 *
 * index.css draws the focus ring only under `data-keyboard`, so clicking a
 * button does not leave a theme-coloured outline behind (a webview sometimes
 * reports :focus-visible for a click as well).
 */
const NAVIGATION_KEYS = new Set([
  "Tab",
  "ArrowUp",
  "ArrowDown",
  "ArrowLeft",
  "ArrowRight",
  "Home",
  "End",
  "PageUp",
  "PageDown",
]);

export function initializeInputModality() {
  const root = document.documentElement;
  window.addEventListener(
    "keydown",
    (event) => {
      if (event.metaKey || event.ctrlKey || event.altKey) return;
      if (NAVIGATION_KEYS.has(event.key)) root.dataset.keyboard = "";
    },
    true,
  );
  window.addEventListener(
    "pointerdown",
    () => {
      delete root.dataset.keyboard;
    },
    true,
  );
}

/** Was the last interaction a keyboard one (a navigation key, no click since)? */
export function isKeyboardModality() {
  return document.documentElement.hasAttribute("data-keyboard");
}
