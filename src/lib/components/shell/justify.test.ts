import { describe, expect, it } from 'vitest';
import type { LayoutItem, Photo } from '../../types';
import { buildTimeline, deriveDays, itemsBetween, DAY_HEADER_H, GAP, YEAR_HEADER_H } from './justify';

let nextId = 1;
/** A photo taken at noon UTC on `day` ("YYYY-MM-DD"), `aspect` wide per unit of height. */
const photo = (day: string, aspect = 1): Photo =>
  ({ id: nextId++, mtime: Date.parse(`${day}T12:00:00Z`) / 1000, width: Math.round(aspect * 1000), height: 1000 }) as Photo;

const photos = (items: LayoutItem[]) => items.filter((i) => i.type === 'photo');
const rowsOf = (items: LayoutItem[]) => {
  const rows = new Map<number, LayoutItem[]>();
  for (const p of photos(items)) rows.set(p.y, [...(rows.get(p.y) ?? []), p]);
  return [...rows.values()];
};

describe('buildTimeline', () => {
  it('is empty for no photos or no width', () => {
    expect(buildTimeline([], 800, 200, null, null).items).toEqual([]);
    expect(buildTimeline([photo('2024-05-01')], 0, 200, null, null).height).toBe(0);
  });

  it('fills every full row exactly to the width, without overlaps', () => {
    const list = Array.from({ length: 23 }, (_, i) => photo('2024-05-01', [1, 1.5, 0.75, 1.33][i % 4]));
    const width = 1000;
    const { items } = buildTimeline(list, width, 200, null, null);
    const rows = rowsOf(items);
    expect(rows.length).toBeGreaterThan(2);
    for (const row of rows.slice(0, -1)) {
      const last = row[row.length - 1] as { x: number; width: number };
      expect(last.x + last.width).toBe(width);
      for (let k = 1; k < row.length; k++) {
        const prev = row[k - 1] as { x: number; width: number };
        expect((row[k] as { x: number }).x).toBe(prev.x + prev.width + GAP);
      }
    }
    // The last, partial row keeps the chosen height instead of stretching.
    const lastRow = rowsOf(items).at(-1)!;
    expect(lastRow[0].height).toBeLessThanOrEqual(200);
    // Every photo is laid out once, in order.
    expect(photos(items).map((p) => (p as { index: number }).index)).toEqual(list.map((_, i) => i));
  });

  it('adds a year heading per year and a day heading per day, with counts', () => {
    const list = [photo('2024-05-02'), photo('2024-05-02'), photo('2024-05-01'), photo('2023-12-31')];
    const { items, yearY, dayY, height } = buildTimeline(list, 2000, 200, null, null);
    const years = items.filter((i) => i.type === 'year-header');
    expect(years.map((y) => [y.year, y.count])).toEqual([[2024, 3], [2023, 1]]);
    expect(yearY.get(2024)).toBe(0);
    expect(dayY.get('2024-05-02')).toBe(YEAR_HEADER_H);
    expect([...dayY.keys()]).toEqual(['2024-05-02', '2024-05-01', '2023-12-31']);
    // Small days share one row and their headings are compact.
    const days = items.filter((i) => i.type === 'day-header');
    expect(days.map((d) => [d.dateKey, d.count, d.compact])).toEqual([
      ['2024-05-02', 2, true], ['2024-05-01', 1, true], ['2023-12-31', 1, false]
    ]);
    expect(height).toBeGreaterThan(2 * (YEAR_HEADER_H + DAY_HEADER_H));
  });

  it('prefers backend counts and places when given', () => {
    const list = [photo('2024-05-01')];
    const summary = new Map([['2024-05-01', { date_key: '2024-05-01', year: 2024, month: 5, day: 1, count: 9, place: 'Pune, India', first_ts: 0 }]]);
    const { items } = buildTimeline(list, 800, 200, summary, new Map([[2024, 42]]));
    expect(items.find((i) => i.type === 'year-header')).toMatchObject({ count: 42 });
    expect(items.find((i) => i.type === 'day-header')).toMatchObject({ count: 9, place: 'Pune, India' });
  });

  it('falls back to the most common place of the loaded photos', () => {
    const list = [
      { ...photo('2024-05-01'), city: 'Goa', country: 'India' },
      { ...photo('2024-05-01'), city: 'Pune', country: 'India' },
      { ...photo('2024-05-01'), city: 'Pune', country: 'India' }
    ] as Photo[];
    const { items } = buildTimeline(list, 800, 200, null, null);
    expect(items.find((i) => i.type === 'day-header')).toMatchObject({ place: 'Pune, India' });
  });

  it('labels undated photos', () => {
    const { items } = buildTimeline([{ ...photo('2024-05-01'), mtime: 0 } as Photo], 800, 200, null, null, false);
    expect(items[0]).toMatchObject({ type: 'day-header', title: 'Unknown date' });
  });

  it('keeps items sorted by y, so itemsBetween can binary-search them', () => {
    const list = Array.from({ length: 60 }, (_, i) => photo(`2024-0${1 + (i % 9)}-1${i % 10}`, 1 + (i % 3) / 2));
    list.sort((a, b) => b.mtime - a.mtime);
    const { items } = buildTimeline(list, 900, 140, null, null);
    for (let k = 1; k < items.length; k++) expect(items[k].y).toBeGreaterThanOrEqual(items[k - 1].y);
  });
});

describe('itemsBetween', () => {
  const items = [0, 100, 200, 300].map((y, k) => ({ type: 'year-header', id: `y${k}`, year: k, count: 0, y, height: 50 }) as LayoutItem);

  it('returns the items whose span meets the window', () => {
    expect(itemsBetween(items, 120, 210).map((i) => i.id)).toEqual(['y1', 'y2']);
    expect(itemsBetween(items, 0, 0).map((i) => i.id)).toEqual(['y0']);
    expect(itemsBetween(items, 351, 999)).toEqual([]);
    expect(itemsBetween([], 0, 100)).toEqual([]);
  });
});

describe('deriveDays', () => {
  it('counts consecutive photos per local day', () => {
    const list = [photo('2024-05-02'), photo('2024-05-02'), photo('2024-05-01')];
    expect(deriveDays(list)).toEqual([
      { date_key: '2024-05-02', year: 2024, month: 5, day: 2, count: 2, place: null, first_ts: list[0].mtime },
      { date_key: '2024-05-01', year: 2024, month: 5, day: 1, count: 1, place: null, first_ts: list[2].mtime }
    ]);
  });
});
