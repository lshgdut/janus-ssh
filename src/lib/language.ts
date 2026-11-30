/**
 * The UI language, kept in the webview's local storage.
 *
 * The language is an i18next concern — the Rust engine has no use for it —
 * so it does not belong in `settings.json` (which the CLI can read and the
 * engine writes). What it *does* need is to survive a restart: without
 * this, the app came back in English every time, whatever the user had
 * picked.
 *
 * The key is namespaced so it cannot collide with anything else in the
 * webview's storage.
 */
const KEY = "janus.language";

export function readLanguage(): string | null {
  try {
    return window.localStorage.getItem(KEY);
  } catch {
    // A webview with storage disabled — not a reason to break the app.
    return null;
  }
}

export function writeLanguage(lang: string): void {
  try {
    window.localStorage.setItem(KEY, lang);
  } catch {
    // Same as above: the language still applies for this session.
  }
}
