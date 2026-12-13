import { beforeEach, describe, expect, it, vi } from 'vitest';
import { get } from 'svelte/store';

/** Loads a fresh copy of the module with `stored` already in localStorage. */
async function load(stored: Record<string, string> = {}) {
  const data = new Map(Object.entries(stored));
  vi.stubGlobal('localStorage', {
    getItem: (k: string) => data.get(k) ?? null,
    setItem: (k: string, v: string) => void data.set(k, v)
  });
  vi.resetModules();
  return { mod: await import('./gridSize'), data };
}

beforeEach(() => vi.unstubAllGlobals());

describe('gridSize', () => {
  it('starts at Comfortable and saves changes', async () => {
    const { mod, data } = await load();
    expect(get(mod.gridSize)).toBe(2);
    expect(mod.GRID_LABELS[2]).toBe('Comfortable');
    mod.setGridSize(4);
    expect(data.get('gridSize')).toBe('4');
  });

  it('restores a saved size and ignores garbage', async () => {
    expect(get((await load({ gridSize: '0' })).mod.gridSize)).toBe(0);
    expect(get((await load({ gridSize: '7' })).mod.gridSize)).toBe(2);
    expect(get((await load({ gridSize: '1.5' })).mod.gridSize)).toBe(2);
  });

  it('maps the old three-step gridDensity onto the middle sizes', async () => {
    expect(get((await load({ gridDensity: '0' })).mod.gridSize)).toBe(1);
    expect(get((await load({ gridDensity: '2' })).mod.gridSize)).toBe(3);
    expect(get((await load({ gridSize: '4', gridDensity: '0' })).mod.gridSize)).toBe(4);
  });

  it('works without localStorage', async () => {
    vi.stubGlobal('localStorage', { getItem: () => { throw new Error('denied'); }, setItem: () => { throw new Error('denied'); } });
    vi.resetModules();
    const mod = await import('./gridSize');
    expect(get(mod.gridSize)).toBe(2);
    expect(() => mod.setGridSize(3)).not.toThrow();
  });

  it('clamps and rounds sizes', async () => {
    const { mod } = await load();
    mod.setGridSize(-3);
    expect(get(mod.gridSize)).toBe(0);
    mod.setGridSize(99);
    expect(get(mod.gridSize)).toBe(mod.ROW_HEIGHTS.length - 1);
    mod.setGridSize(1.6);
    expect(get(mod.gridSize)).toBe(2);
  });

  it('lets the grid on screen animate steps, and falls back when it declines', async () => {
    const { mod } = await load();
    const animate = vi.fn(() => true);
    mod.setGridAnimator(animate);
    mod.stepGridSize(3);
    expect(animate).toHaveBeenCalledWith(3);
    expect(get(mod.gridSize)).toBe(2); // the animator sets the size when its animation ends

    const declines = vi.fn(() => false);
    mod.setGridAnimator(declines);
    mod.stepGridSize(1);
    expect(get(mod.gridSize)).toBe(1);
  });

  it('only lets the current animator unregister itself', async () => {
    const { mod } = await load();
    const first = vi.fn(() => true);
    const second = vi.fn(() => true);
    mod.setGridAnimator(first);
    mod.setGridAnimator(second);
    mod.setGridAnimator(null, first); // a grid that already lost its turn unmounts
    mod.stepGridSize(0);
    expect(second).toHaveBeenCalledWith(0);
    mod.setGridAnimator(null, second);
    mod.stepGridSize(4);
    expect(get(mod.gridSize)).toBe(4);
  });
});
