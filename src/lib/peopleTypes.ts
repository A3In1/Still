// People page data layer: shared types, Tauri calls, and small per-viewer preferences kept in localStorage.
import { invoke } from '@tauri-apps/api/core';

export type FaceRef = {
  face_id: number;
  photo_id: number;
  photo_path: string;
  /** JSON "[x1,y1,x2,y2]" in original oriented pixel coordinates. */
  bbox: string;
  revision: string;
  frame_ms: number | null;
  frame_source: string | null;
  photo_width: number | null;
  photo_height: number | null;
  quality: number | null;
  /** Stored crop, when the backend has one. */
  thumbnail_b64?: string | null;
};

export type PhotoRef = {
  photo_id: number;
  path: string;
  revision: string;
  thumbhash: string | null;
  width: number | null;
  height: number | null;
};

export type PersonCard = {
  id: number;
  name: string;
  user_named: boolean;
  photo_count: number;
  latest_taken_at: number | null;
  cover: FaceRef | null;
  context: PhotoRef[];
  /** Hidden from People by the user. */
  hidden?: boolean;
};

export type ReviewFace = {
  face_id: number;
  photo_id: number;
  photo_path: string;
  bbox: string;
  revision: string;
  frame_ms: number | null;
  frame_source: string | null;
  person_id: number | null;
  person_name: string | null;
  score: number;
  margin: number;
};

export type MergeSuggestion = { a_id: number; a_name: string; b_id: number; b_name: string; score: number };

/** FaceRecord returned by get_faces_by_person. */
export type PersonFace = {
  id: number;
  photo_id: number;
  photo_path: string;
  person_id: number | null;
  bbox: string;
  confidence: number;
  frame_ms?: number | null;
  frame_source?: string | null;
  source_revision: string;
  thumbnail_b64?: string | null;
};

export type FaceStatus = { running: boolean; processed: number; failed: number; message: string };

export function loadPeopleCards(): Promise<PersonCard[]> {
  return invoke<PersonCard[]>('get_people_cards');
}

export function loadReviewFaces(personId: number | null, limit: number): Promise<ReviewFace[]> {
  return invoke<ReviewFace[]>('get_review_faces', { personId, limit });
}

export function batchReview(personId: number, confirm: number[], reject: number[]): Promise<void> {
  return invoke('batch_review_faces', { personId, confirm, reject });
}

export function mergePeople(sourceId: number, targetId: number): Promise<void> {
  return invoke('merge_people', { sourceId, targetId });
}

export function loadMergeSuggestions(limit: number): Promise<MergeSuggestion[]> {
  return invoke<MergeSuggestion[]>('get_merge_suggestions', { limit });
}

export function renamePerson(personId: number, newName: string): Promise<void> {
  return invoke('rename_person', { personId, newName });
}

export function loadPersonFaces(personId: number): Promise<PersonFace[]> {
  return invoke<PersonFace[]>('get_faces_by_person', { personId });
}

// ---- localStorage preferences (per viewer, best effort) ----
function readJson<T>(key: string, fallback: T): T {
  try {
    const raw = localStorage.getItem(key);
    return raw ? (JSON.parse(raw) as T) : fallback;
  } catch { return fallback; }
}
function writeJson(key: string, value: unknown) {
  try { localStorage.setItem(key, JSON.stringify(value)); } catch { /* storage unavailable */ }
}

export const prefs = {
  order: () => readJson<number[]>('people.order', []),
  setOrder: (ids: number[]) => writeJson('people.order', ids),
  dismissedMerges: () => new Set(readJson<string[]>('people.dismissedMerges', [])),
  setDismissedMerges: (keys: Set<string>) => writeJson('people.dismissedMerges', [...keys]),
  sort: () => readJson<SortMode>('people.sort', 'custom'),
  setSort: (mode: SortMode) => writeJson('people.sort', mode)
};

export type SortMode = 'custom' | 'photos' | 'recent' | 'name';
export const SORT_LABELS: Record<SortMode, string> = { custom: 'Custom order', photos: 'Most photos', recent: 'Recent', name: 'Name' };

export function mergeKey(a: number, b: number) { return a < b ? `${a}-${b}` : `${b}-${a}`; }

const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
/** "14 Sep 2025" from Unix seconds. */
export function shortDate(seconds: number | null): string {
  if (!seconds) return '';
  const d = new Date(seconds * 1000);
  return `${d.getDate()} ${MONTHS[d.getMonth()]} ${d.getFullYear()}`;
}

export function plural(n: number, word: string) {
  return `${n.toLocaleString('en-US')} ${word}${n === 1 ? '' : 's'}`;
}

export function parseBox(bbox: string): [number, number, number, number] | null {
  try {
    const box = JSON.parse(bbox);
    if (Array.isArray(box) && box.length === 4 && box.every(v => Number.isFinite(v)) && box[2] > box[0] && box[3] > box[1]) {
      return box as [number, number, number, number];
    }
  } catch { /* invalid */ }
  return null;
}

export type MenuItem = { label: string; action: () => void; danger?: boolean; disabled?: boolean };
