import { describe, expect, it } from 'vitest';
import { formatDayDateShort, photoDateShort } from './utils';

describe('photoDateShort', () => {
  const mtime = Date.parse('2014-08-15T12:00:00Z') / 1000;
  it('marks only a date that is the file’s own', () => {
    const plain = formatDayDateShort(mtime);
    expect(plain).toContain('2014');
    expect(photoDateShort({ mtime, date_source: 'file' })).toBe(`${plain} (uncertain)`);
    expect(photoDateShort({ mtime, date_source: 'photo' })).toBe(plain);
    expect(photoDateShort({ mtime, date_source: 'google' })).toBe(plain);
    expect(photoDateShort({ mtime, date_source: null })).toBe(plain);
  });
});
