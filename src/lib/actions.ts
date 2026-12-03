// Photo actions shared by the grid's selection bar and the lightbox. Every backend call emits
// `index_updated`, so open views reload themselves; callers only patch what they show right now.
import { writable } from 'svelte/store';
import { invoke } from '@tauri-apps/api/core';
import { ask, message } from '@tauri-apps/plugin-dialog';
import { formatCount } from './utils';
import type { Photo } from './types';

export type Toast = { text: string; action?: { label: string; run: () => void } };
export const toast = writable<Toast | null>(null);
let toastTimer: ReturnType<typeof setTimeout> | undefined;
export function showToast(t: Toast) {
  toast.set(t);
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => toast.set(null), 6000);
}

/** Runs a backend call, reporting failure as a toast. Resolves to the result, or null on failure. */
async function attempt<T>(call: () => Promise<T>): Promise<T | null> {
  try {
    return await call();
  } catch (e) {
    console.error(e);
    showToast({ text: String(e) });
    return null;
  }
}

const items = (n: number) => formatCount(n, 'item');

export async function setFlag(ids: number[], flag: 'favorite' | 'archived', value: boolean): Promise<boolean> {
  const ok = (await attempt(() => invoke<number[]>('set_photo_flag', { ids, flag, value }))) !== null;
  if (ok && flag === 'archived') {
    showToast({ text: value ? `Archived ${items(ids.length)}` : `Unarchived ${items(ids.length)}`, action: { label: 'Undo', run: () => void setFlag(ids, flag, !value) } });
  }
  return ok;
}

/** Moves to Still's Trash (no confirm) and offers Undo. Live Photo partners move along. */
export async function moveToTrash(ids: number[]): Promise<boolean> {
  const trashed = await attempt(() => invoke<number[]>('trash_photos', { ids }));
  if (trashed === null) return false;
  showToast({ text: `Moved ${items(ids.length)} to Trash`, action: { label: 'Undo', run: () => void restoreFromTrash(trashed, true) } });
  return true;
}

export async function restoreFromTrash(ids: number[], quiet = false): Promise<boolean> {
  const ok = (await attempt(() => invoke<number[]>('restore_photos', { ids }))) !== null;
  if (ok && !quiet) showToast({ text: `Restored ${items(ids.length)}` });
  return ok;
}

export async function deletePermanently(ids: number[]): Promise<boolean> {
  const yes = await ask(`Delete ${items(ids.length)} permanently? This can't be undone.`, { title: 'Delete permanently', kind: 'warning', okLabel: 'Delete' });
  return yes && (await attempt(() => invoke<number[]>('delete_permanently', { ids }))) !== null;
}

export async function emptyTrash(): Promise<boolean> {
  const yes = await ask(`Permanently delete everything in the Trash? This can't be undone.`, { title: 'Empty Trash', kind: 'warning', okLabel: 'Empty Trash' });
  return yes && (await attempt(() => invoke<number[]>('empty_trash'))) !== null;
}

// ---- Edit ----------------------------------------------------------------------------------
export type Edit = { turns: number; flip?: boolean; angle?: number; crop?: [number, number, number, number]; color?: number[] };

/** Live/Motion Photos, animations, videos and 360° photos would lose their motion or projection. */
export const canEdit = (p: Photo) =>
  p.media_type !== 'video' && !['live', 'motion_embedded', 'animated'].includes(p.media_subtype ?? '') && p.projection !== 'equirectangular' && !p.trashed_at;

/** Asks "Apply to original" or "Save a copy" (the user wants this asked every time), then edits. */
export async function editPhotos(photos: Photo[], edit: Edit): Promise<boolean> {
  const rotateOnly = !edit.crop && !edit.angle && !edit.flip && !edit.color;
  // Mirrors edit.rs: JPEG/PNG (and TIFF for a plain rotate) can be rewritten; others get a JPEG copy.
  const rewritable = rotateOnly ? /\.(jpe?g|png|tiff?)$/i : /\.(jpe?g|png)$/i;
  const others = photos.filter((p) => !rewritable.test(p.path)).length;
  const note = !others ? '' : `\n\n${photos.length === 1 ? 'Still can’t rewrite this format' : `Still can’t rewrite ${items(others)} (such as HEIC or RAW)`}, so “Apply to original” saves a JPEG copy instead.`;
  const what = rotateOnly ? (photos.length === 1 ? 'Rotate this photo' : `Rotate ${items(photos.length)}`) : 'Save this edit';
  const [ORIGINAL, COPY] = ['Apply to original', 'Save a copy'];
  const choice = await message(`${what} in the original file, or save the result as a new JPEG next to it?${note}`, {
    title: rotateOnly ? 'Rotate' : 'Save edit',
    buttons: { yes: ORIGINAL, no: COPY, cancel: 'Cancel' }
  });
  const copy = choice === COPY || choice === 'No' ? true : choice === ORIGINAL || choice === 'Yes' ? false : null;
  if (copy === null) return false;
  const report = await attempt(() => invoke<{ paths: string[]; copies: number; errors: string[] }>('edit_photos', { ids: photos.map((p) => p.id), edit, copy }));
  if (!report) return false;
  if (report.errors.length) console.error(report.errors);
  const done = report.paths.length;
  const copies = report.copies ? (report.copies === done ? `Saved ${formatCount(done, 'copy', 'copies')}` : `${formatCount(report.copies, 'copy', 'copies')} saved`) : '';
  const text = report.copies === done ? copies : [rotateOnly ? `Rotated ${items(done)}` : 'Saved', copies].filter(Boolean).join(' · ');
  showToast({ text: report.errors.length ? `${text || 'Nothing saved'} · ${report.errors.length} failed: ${report.errors[0]}` : text });
  return done > 0;
}
