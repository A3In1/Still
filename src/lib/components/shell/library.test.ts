import { beforeEach, describe, expect, it, vi } from 'vitest';
import { get } from 'svelte/store';

const invoke = vi.fn();
const listeners = new Map<string, (e: { payload: unknown }) => void>();
const unlisten = vi.fn();
const open = vi.fn();
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...a: unknown[]) => invoke(...a) }));
vi.mock('@tauri-apps/api/event', () => ({
  listen: async (event: string, fn: (e: { payload: unknown }) => void) => { listeners.set(event, fn); return unlisten; }
}));
vi.mock('@tauri-apps/plugin-dialog', () => ({ open: (...a: unknown[]) => open(...a) }));

const lib = await import('./library');
const emit = (event: string, payload: unknown) => listeners.get(event)!({ payload });
const flush = () => new Promise((r) => setTimeout(r, 0));

/** Backend stub: `start_scan` returns `scan` (or throws it if it's an Error); other commands reject. */
function backend(scan: unknown, extra: Record<string, unknown> = {}) {
  invoke.mockImplementation(async (cmd: string) => {
    if (cmd === 'start_scan') { if (scan instanceof Error) throw scan; return scan; }
    if (cmd in extra) return extra[cmd];
    throw new Error(`no ${cmd}`);
  });
}

beforeEach(() => {
  invoke.mockReset();
  open.mockReset();
  unlisten.mockReset();
  listeners.clear();
  vi.stubGlobal('localStorage', { setItem: vi.fn(), getItem: () => null });
  lib.importState.set({ scanning: false, result: '', error: '' });
  lib.indexStatus.set({ indexing: false, checked: 0, errors: '' });
});

describe('scanFolder', () => {
  it('remembers the folder, reports the result and refreshes the library', async () => {
    const summary = [{ date_key: '2024-05-01' }];
    backend({ checked: 1500, indexed: 1200, unchanged: 300, errors: ['a.heic: unreadable'] }, { get_timeline_summary: summary });
    const before = get(lib.scanCompleted);
    const run = lib.scanFolder('/photos');
    expect(get(lib.importState).scanning).toBe(true);
    expect(get(lib.indexStatus).indexing).toBe(true);
    await run;
    await flush();
    expect(invoke).toHaveBeenCalledWith('start_scan', { path: '/photos' });
    expect(get(lib.scanPath)).toBe('/photos');
    expect(localStorage.setItem).toHaveBeenCalledWith('lastScanPath', '/photos');
    expect(get(lib.importState)).toEqual({ scanning: false, result: '1,200 indexed · 300 unchanged', error: 'a.heic: unreadable' });
    expect(get(lib.indexStatus).indexing).toBe(false);
    expect(get(lib.scanCompleted)).toBe(before + 1);
    expect(get(lib.timelineSummary)).toEqual(summary);
  });

  it('shows a failed scan as an error and still finishes', async () => {
    backend(new Error('folder is gone'));
    const before = get(lib.scanCompleted);
    await lib.scanFolder('/gone');
    await flush();
    expect(get(lib.importState)).toEqual({ scanning: false, result: '', error: 'Error: folder is gone' });
    expect(get(lib.indexStatus).indexing).toBe(false);
    expect(get(lib.scanCompleted)).toBe(before + 1);
    expect(get(lib.timelineSummary)).toBeNull(); // summary unavailable → callers derive it
  });

  it('ignores an empty path', async () => {
    expect(await lib.scanFolder('')).toBe(false);
    expect(invoke).not.toHaveBeenCalled();
  });

  it('scans a folder added during a scan once that one is done', async () => {
    let finish = (_: unknown) => {};
    const report = { checked: 1, indexed: 1, unchanged: 0, errors: [] };
    invoke.mockImplementation((command: string, args?: { path: string }) =>
      command === 'start_scan' && args?.path === '/a' ? new Promise((done) => (finish = done)) : Promise.resolve(command === 'start_scan' ? report : null));
    const scans = () => invoke.mock.calls.filter(([c]) => c === 'start_scan').map(([, a]) => a.path);
    const first = lib.scanFolder('/a');
    const second = lib.scanFolder('/b');
    await flush();
    expect(scans()).toEqual(['/a']);
    finish(report);
    expect(await Promise.all([first, second])).toEqual([true, true]);
    expect(scans()).toEqual(['/a', '/b']);
  });

  it('checks every folder and does not remember one that failed', async () => {
    invoke.mockImplementation(async (command: string, args?: { path: string }) => {
      if (command !== 'start_scan') return null;
      if (args?.path === '/gone') throw 'not found';
      return { checked: 2, indexed: 1, unchanged: 1, errors: [] };
    });
    expect(await lib.scanFolders(['/a', '/b', '/gone'])).toBe(false);
    expect(get(lib.importState)).toEqual({ scanning: false, result: '2 indexed · 2 unchanged', error: '/gone: not found' });
    expect(get(lib.scanPath)).toBe('/b');
  });
});

describe('pickFolder', () => {
  it('returns a single chosen folder, or null', async () => {
    open.mockResolvedValueOnce('/photos');
    expect(await lib.pickFolder()).toBe('/photos');
    expect(open).toHaveBeenCalledWith({ directory: true, multiple: false });
    open.mockResolvedValueOnce(null);
    expect(await lib.pickFolder()).toBeNull();
    vi.spyOn(console, 'error').mockImplementationOnce(() => {});
    open.mockRejectedValueOnce(new Error('no dialog'));
    expect(await lib.pickFolder()).toBeNull();
  });

  it('importPhotos does nothing when the dialog is cancelled', async () => {
    open.mockResolvedValueOnce(null);
    await lib.importPhotos();
    expect(invoke).not.toHaveBeenCalled();
  });
});

describe('startStatusListeners', () => {
  it('tracks progress and per-folder errors, and cleans up', async () => {
    vi.useFakeTimers();
    try {
      backend(null, { get_face_scan_status: { running: true, processed: 3, failed: 0, message: '' } });
      const stop = lib.startStatusListeners();
      await vi.advanceTimersByTimeAsync(0);
      expect(get(lib.faceStatus)).toMatchObject({ running: true, processed: 3 });

      emit('scan_progress', { done: 40, total: 100 });
      expect(get(lib.indexStatus)).toMatchObject({ indexing: true, checked: 40 });
      // No completion event: the safety net turns indexing off after 4 s.
      await vi.advanceTimersByTimeAsync(4000);
      expect(get(lib.indexStatus).indexing).toBe(false);

      emit('index_status', { path: '/a', errors: ['x'] });
      emit('index_status', { path: '/b', errors: ['y'] });
      expect(get(lib.indexStatus).errors).toBe('x; y');
      emit('index_status', { path: '/a', errors: [] });
      expect(get(lib.indexStatus).errors).toBe('y');

      // Bursts of index updates refresh the library once.
      invoke.mockClear();
      emit('index_updated', null);
      emit('index_updated', null);
      await vi.advanceTimersByTimeAsync(800);
      expect(invoke.mock.calls.filter(([c]) => c === 'get_timeline_summary')).toHaveLength(1);

      stop();
      expect(unlisten).toHaveBeenCalledTimes(4);
      invoke.mockClear();
      emit('index_updated', null);
      await vi.advanceTimersByTimeAsync(800);
      expect(invoke).not.toHaveBeenCalled();
    } finally {
      vi.useRealTimers();
    }
  });
});
