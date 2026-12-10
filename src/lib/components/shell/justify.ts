// Justified-row timeline layout: year headings, day headers and photo rows that keep each photo's aspect ratio.
import type { LayoutItem, Photo, TimelineDay } from '../../types';
import { dateKey } from '../../utils';
import { aspectOf } from './thumbs';

export const GAP = 4; // keep in sync with --photo-gap
export const YEAR_HEADER_H = 64;
export const YEAR_TOP_MARGIN = 24;
export const DAY_HEADER_H = 46;
export const DAY_GAP = 32;
/** Space between days that share a row. */
export const DAY_SIDE_GAP = 20;
/** A shared row may grow this much past the chosen size to fill the width; beyond that it stays left-aligned. */
const MAX_STRETCH = 1.35;

type Group = { key: string; year: number; start: number; end: number };

export type TimelineLayout = {
  items: LayoutItem[];
  height: number;
  dayY: Map<string, number>;
  yearY: Map<number, number>;
};

/** Most common "City, Country" in a list of photos, for when the backend summary is unavailable. */
function commonPlace(photos: Photo[]): string | null {
  const counts = new Map<string, number>();
  for (const p of photos) {
    if (!p.city) continue;
    const name = p.country ? `${p.city}, ${p.country}` : p.city;
    counts.set(name, (counts.get(name) || 0) + 1);
  }
  let best: string | null = null;
  let max = 0;
  for (const [name, n] of counts) if (n > max) { best = name; max = n; }
  return best;
}

export function buildTimeline(
  photos: Photo[],
  width: number,
  rowHeight: number,
  summary: Map<string, TimelineDay> | null,
  yearCounts: Map<number, number> | null,
  withYears = true
): TimelineLayout {
  const items: LayoutItem[] = [];
  const dayY = new Map<string, number>();
  const yearY = new Map<number, number>();
  if (width <= 0 || !photos.length) return { items, height: 0, dayY, yearY };

  // Group consecutive photos by local day.
  const groups: Group[] = [];
  for (let i = 0; i < photos.length; i++) {
    const key = dateKey(photos[i].mtime);
    const last = groups[groups.length - 1];
    if (last && last.key === key) last.end = i + 1;
    else groups.push({ key, year: Number(key.slice(0, 4)), start: i, end: i + 1 });
  }

  // Counts derived from the loaded photos, used only when the summary lacks them.
  let loadedYearCounts: Map<number, number> | null = null;
  if (withYears && !yearCounts) {
    loadedYearCounts = new Map();
    for (const g of groups) loadedYearCounts.set(g.year, (loadedYearCounts.get(g.year) || 0) + g.end - g.start);
  }

  let y = 0;
  let currentYear: number | null = null;
  let rowsInYear = 0;
  /** Vertical space before a new row of days (none right under a year heading). */
  const gapBefore = () => { if (rowsInYear++ > 0) y += DAY_GAP - GAP; };
  const aspects = (g: Group) => { let a = 0; for (let i = g.start; i < g.end; i++) a += aspectOf(photos[i]); return a; };
  const header = (g: Group, gi: number, x: number, w: number | undefined, compact: boolean) => {
    const groupPhotos = photos.slice(g.start, g.end);
    const day = summary?.get(g.key);
    if (!dayY.has(g.key)) dayY.set(g.key, y);
    items.push({
      type: 'day-header', id: `d-${g.key}-${gi}`,
      title: photos[g.start].mtime ? '' : 'Unknown date', // dated headers are formatted by PhotoGrid.dayTitle
      place: day ? day.place : commonPlace(groupPhotos),
      count: day ? day.count : groupPhotos.length,
      dateKey: g.key, y, height: DAY_HEADER_H, x, width: w, compact
    });
  };
  const photo = (idx: number, x: number, w: number, h: number) =>
    items.push({ type: 'photo', id: `p-${photos[idx].id}`, index: idx, photo: photos[idx], x, y, width: w, height: h });

  // Days that fit on one row share it, side by side (each keeps its own heading), so a day with
  // one or two photos doesn't leave the rest of the row empty.
  let strip: { g: Group; gi: number; sum: number }[] = [];
  let stripWidth = 0;
  const flush = () => {
    if (!strip.length) return;
    gapBefore();
    const n = strip.reduce((k, b) => k + b.g.end - b.g.start, 0);
    const gaps = GAP * (n - strip.length) + DAY_SIDE_GAP * (strip.length - 1);
    const sum = strip.reduce((a, b) => a + b.sum, 0);
    let h = (width - gaps) / sum;
    const fill = h <= rowHeight * MAX_STRETCH;
    if (!fill) h = rowHeight;
    const rh = Math.round(h);
    const compact = strip.length > 1;
    let x = 0;
    for (const b of strip) {
      const w = Math.round(b.sum * h + GAP * (b.g.end - b.g.start - 1));
      header(b.g, b.gi, x, strip.length > 1 ? w : undefined, compact);
      x += w + DAY_SIDE_GAP;
    }
    y += DAY_HEADER_H;
    x = 0;
    strip.forEach((b, bi) => {
      for (let i = b.g.start; i < b.g.end; i++) {
        const lastOfRow = fill && bi === strip.length - 1 && i === b.g.end - 1;
        const w = lastOfRow ? width - x : Math.max(1, Math.round(aspectOf(photos[i]) * h));
        photo(i, x, w, rh);
        x += w + (i === b.g.end - 1 ? DAY_SIDE_GAP : GAP);
      }
    });
    y += rh + GAP;
    strip = [];
    stripWidth = 0;
  };

  for (let gi = 0; gi < groups.length; gi++) {
    const g = groups[gi];
    if (withYears && g.year !== currentYear) {
      flush();
      if (currentYear !== null) y += YEAR_TOP_MARGIN;
      currentYear = g.year;
      rowsInYear = 0;
      if (!yearY.has(g.year)) yearY.set(g.year, y);
      const count = yearCounts?.get(g.year) ?? loadedYearCounts?.get(g.year) ?? 0;
      items.push({ type: 'year-header', id: `y-${g.year}-${gi}`, year: g.year, count, y, height: YEAR_HEADER_H });
      y += YEAR_HEADER_H;
    }

    const sum = aspects(g);
    const natural = sum * rowHeight + GAP * (g.end - g.start - 1);
    if (natural <= width) {
      if (strip.length && stripWidth + DAY_SIDE_GAP + natural > width) flush();
      stripWidth += (strip.length ? DAY_SIDE_GAP : 0) + natural;
      strip.push({ g, gi, sum });
      continue;
    }

    // A day too big for one row: its own heading, then justified rows.
    flush();
    gapBefore();
    header(g, gi, 0, undefined, false);
    y += DAY_HEADER_H;
    let row: number[] = [];
    let rowSum = 0;
    const place = (h: number, fill: boolean) => {
      let x = 0;
      const rh = Math.round(h);
      for (let k = 0; k < row.length; k++) {
        const idx = row[k];
        const w = fill && k === row.length - 1 ? width - x : Math.max(1, Math.round(aspectOf(photos[idx]) * h));
        photo(idx, x, w, rh);
        x += w + GAP;
      }
      y += rh + GAP;
      row = [];
      rowSum = 0;
    };
    for (let i = g.start; i < g.end; i++) {
      row.push(i);
      rowSum += aspectOf(photos[i]);
      const gaps = GAP * (row.length - 1);
      if (rowSum * rowHeight + gaps >= width) place((width - gaps) / rowSum, true);
    }
    if (row.length) {
      const gaps = GAP * (row.length - 1);
      place(Math.min(rowHeight, (width - gaps) / rowSum), false);
    }
  }
  flush();
  return { items, height: y, dayY, yearY };
}

/** Day summary built from loaded photos (in display order), for when the backend summary is unavailable. */
export function deriveDays(list: Photo[]): TimelineDay[] {
  const out: TimelineDay[] = [];
  for (const p of list) {
    const key = dateKey(p.mtime);
    const last = out[out.length - 1];
    if (last && last.date_key === key) { last.count++; continue; }
    const [y, m, d] = key.split('-').map(Number);
    out.push({ date_key: key, year: y, month: m, day: d, count: 1, place: null, first_ts: p.mtime });
  }
  return out;
}

/** Items whose vertical span meets [top, bottom]; items are sorted by y (binary search for the first). */
export function itemsBetween(items: LayoutItem[], top: number, bottom: number): LayoutItem[] {
  let lo = 0, hi = items.length;
  while (lo < hi) { const m = (lo + hi) >> 1; if (items[m].y + items[m].height < top) lo = m + 1; else hi = m; }
  let end = lo;
  while (end < items.length && items[end].y <= bottom) end++;
  return items.slice(lo, end);
}
