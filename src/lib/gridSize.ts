// One grid size for every photo grid: pinch, ⌘+/⌘− and the header button all step through it.
import { writable } from 'svelte/store';

/** Row heights in px, smallest first. */
export const ROW_HEIGHTS = [90, 140, 200, 280, 400];
export const GRID_LABELS = ['Smallest', 'Small', 'Comfortable', 'Large', 'Largest'];

function saved(): number {
  try {
    const v = localStorage.getItem('gridSize');
    if (v !== null && /^[0-4]$/.test(v)) return Number(v);
    // Older builds stored three sizes (0–2) under gridDensity; they map onto the middle three.
    const old = localStorage.getItem('gridDensity');
    if (old !== null && /^[0-2]$/.test(old)) return Number(old) + 1;
  } catch {}
  return 2;
}

export const gridSize = writable(saved());
gridSize.subscribe((v) => { try { localStorage.setItem('gridSize', String(v)); } catch {} });

export const setGridSize = (v: number) => gridSize.set(Math.max(0, Math.min(ROW_HEIGHTS.length - 1, Math.round(v))));

/** The size closest to a row height, compared on a log scale like the pinch itself. */
export const nearestSize = (h: number) =>
  ROW_HEIGHTS.reduce((best, r, i) => (Math.abs(Math.log(r / h)) < Math.abs(Math.log(ROW_HEIGHTS[best] / h)) ? i : best), 0);
