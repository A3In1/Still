// What differs between macOS, Windows and Linux in the UI: shortcut labels, the file manager's
// name, and path separators. Paths from the backend always use '/', but names typed or pasted on
// Windows can hold '\', so splitting accepts both.
const platform = typeof navigator !== 'undefined' ? navigator.platform : '';

export const isMac = /Mac|iPhone|iPad/.test(platform);
export const isWindows = /Win/.test(platform);
export const isLinux = /Linux/.test(platform);

/** Label of the shortcut modifier: ⌘ on Mac, Ctrl on Windows and Linux. */
export const modKey = isMac ? '⌘' : 'Ctrl';

/** "Show in Finder" and its Windows and Linux equivalents. */
export const revealLabel = isMac ? 'Show in Finder' : isWindows ? 'Show in Explorer' : 'Show in folder';

/** The last part of a path: a file or folder name. */
export const baseName = (path: string) => path.split(/[\\/]/).pop() || path;

/** The name of the folder that holds `path`. */
export const parentName = (path: string) => path.split(/[\\/]/).slice(-2, -1)[0] ?? '';
