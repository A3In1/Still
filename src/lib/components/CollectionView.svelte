<script lang="ts">
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import PhotoGrid from './PhotoGrid.svelte';
  import PageHeader from './shell/PageHeader.svelte';
  import { emptyTrash } from '../actions';
  import { formatCount } from '../utils';
  import type { Photo } from '../types';

  /** Favorites, Archive and Trash: flat lists from `get_collection`, shown in the shared grid. */
  export let view: 'favorites' | 'archive' | 'trash' | 'blurry' | 'folder';
  /** For view 'folder': the folder (its subfolders' photos are included). */
  export let folder: string | null = null;
  /** False when the page around it already has a title (Clean up). */
  export let header = true;

  const PAGE_SIZE = 500;
  const COPY = {
    favorites: { title: 'Favorites', empty: 'No favorites yet', hint: 'Use the heart on a photo, or press F in the viewer.' },
    archive: { title: 'Archive', empty: 'Nothing archived', hint: 'Archived photos are hidden from Photos but stay in People and search.' },
    trash: { title: 'Trash', empty: 'Trash is empty', hint: 'Items in the Trash are deleted permanently after 30 days.' },
    folder: { title: 'Folder', empty: 'No photos in this folder', hint: 'Photos in this folder and its subfolders show up here.' },
    blurry: { title: 'Blurry & dark', empty: 'Nothing blurry or dark', hint: 'Photos are checked as their thumbnails are made, so new ones may take a moment to appear.' }
  };

  let photos: Photo[] = [];
  let hasMore = false;
  let loading = true;
  let generation = 0;
  let pending: Promise<void> | null = null;

  async function reload() {
    const gen = ++generation;
    const limit = Math.max(PAGE_SIZE, photos.length);
    try {
      const result = await invoke<Photo[]>('get_collection', { view, folder, offset: 0, limit });
      if (gen !== generation) return;
      photos = result;
      hasMore = result.length === limit;
    } catch (e) {
      console.error(e);
    } finally {
      if (gen === generation) loading = false;
    }
  }

  function loadMore(): Promise<void> {
    if (pending || !hasMore) return pending ?? Promise.resolve();
    const gen = generation;
    pending = (async () => {
      try {
        const result = await invoke<Photo[]>('get_collection', { view, folder, offset: photos.length, limit: PAGE_SIZE });
        if (gen !== generation) return;
        const seen = new Set(photos.map((p) => p.id));
        photos = [...photos, ...result.filter((p) => !seen.has(p.id))];
        hasMore = result.length === PAGE_SIZE;
      } catch { hasMore = false; }
      finally { pending = null; }
    })();
    return pending;
  }

  async function onEmptyTrash() {
    if (await emptyTrash()) { photos = []; void reload(); }
  }

  onMount(() => {
    let disposed = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let unlisten: (() => void) | undefined;
    void reload();
    listen('index_updated', () => {
      clearTimeout(timer);
      timer = setTimeout(() => { if (!disposed) void reload(); }, 300);
    }).then((un) => { if (disposed) un(); else unlisten = un; }).catch(() => { /* outside Tauri */ });
    return () => { disposed = true; clearTimeout(timer); unlisten?.(); };
  });
</script>

<PhotoGrid
  {photos}
  {hasMore}
  {loadMore}
  {view}
  emptyTitle={loading ? '' : COPY[view].empty}
  emptyText={loading ? '' : COPY[view].hint}
>
  <svelte:fragment slot="header">{#if $$slots.header}<slot name="header" count={photos.length} more={hasMore} />{:else if header}<PageHeader
    title={COPY[view].title}
    subtitle={loading ? '' : `${hasMore ? 'More than ' : ''}${formatCount(photos.length, 'item')}${view === 'trash' && photos.length ? ' · deleted after 30 days' : ''}`}
    tab={null}
  >
    <svelte:fragment slot="actions">
      {#if view === 'trash' && photos.length}
        <button class="empty-btn" on:click={onEmptyTrash}>Empty Trash</button>
      {/if}
    </svelte:fragment>
  </PageHeader>{/if}</svelte:fragment>
</PhotoGrid>

<style>
  .empty-btn {
    height: 36px;
    padding: 0 14px;
    margin-top: 6px;
    background: var(--bg);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-control);
    font: inherit;
    font-size: var(--fs-body);
    color: var(--danger);
    cursor: pointer;
  }
  .empty-btn:hover { background: var(--surface-hover); }
  .empty-btn:focus-visible { outline: 2px solid var(--text); outline-offset: 2px; }
</style>
