/** Still runs on macOS, Windows and Linux; shortcuts use ⌘ on a Mac and Ctrl elsewhere. */
export const isMac = typeof navigator !== 'undefined' && /Mac|iPhone|iPad/.test(navigator.platform);
export const modKey = isMac ? '⌘' : 'Ctrl';
