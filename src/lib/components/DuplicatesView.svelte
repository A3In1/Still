<script lang="ts">
  import { baseName, parentName } from '$lib/platform';
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import PageHeader from './shell/PageHeader.svelte';
  import SleepyCat from './shell/SleepyCat.svelte';
  import LazyPreview from './LazyPreview.svelte';
  import CollectionView from './CollectionView.svelte';
  import CompareView from './CompareView.svelte';
  import { ask } from '@tauri-apps/plugin-dialog';
  import { moveToTrash, showToast } from '../actions';
  import { formatBytes, formatCount, formatDayDateShort } from '../utils';
  import type { Photo } from '../types';

  /** Clean up: duplicate copies, burst frames (best frame picked), and blurry or badly exposed photos. */
  type Tab = 'duplicates' | 'bursts' | 'blurry';
  let tab: Tab = 'duplicates';
  const TABS: [Tab, string][] = [['duplicates', 'Duplicates'], ['bursts', 'Bursts'], ['blurry', 'Blurry & dark']];

  /** Groups from `get_duplicates` / `get_bursts`, best first. The user keeps one per group. */
  let groups: Photo[][] = [];
  let keep: Record<number, number> = {}; // group's first id -> kept photo id
  let loading = true;
  let comparing: Photo[] | null = null;
  let generation = 0;

  async function reload() {
    if (tab === 'blurry') return;
    const gen = ++generation;
    try {
      const result = await invoke<Photo[][]>(tab === 'bursts' ? 'get_bursts' : 'get_duplicates');
      if (gen === generation) groups = result;
    } catch (e) { console.error(e); }
    finally { if (gen === generation) loading = false; }
  }
  function switchTab(t: Tab) {
    if (t === tab) return;
    tab = t; groups = []; keep = {}; loading = true;
    void reload();
  }

  const kept = (g: Photo[]) => keep[g[0].id] ?? g[0].id;
  const drop = (g: Photo[]) => { groups = groups.filter((x) => x !== g); };

  /** In a burst the kept frame becomes the stack's cover first, so it stays on the timeline. */
  async function keepCover(g: Photo[]) {
    const id = kept(g);
    if (tab === 'bursts' && g.find((p) => p.id === id)?.stack_role !== 'cover') await invoke('set_stack_cover', { id });
  }
  async function trashOthers(g: Photo[]) {
    try { await keepCover(g); } catch (e) { showToast({ text: String(e) }); return; }
    if (await moveToTrash(g.filter((p) => p.id !== kept(g)).map((p) => p.id))) drop(g);
  }
  async function keepBestEverywhere() {
    const extra = groups.reduce((n, g) => n + g.length - 1, 0);
    const yes = await ask(`Keep the chosen frame of each of the ${formatCount(groups.length, 'burst')} and move the other ${formatCount(extra, 'photo')} to the Trash? You can restore them from the Trash for 30 days.`, { title: 'Keep the best frames', kind: 'warning', okLabel: 'Move to Trash' });
    if (!yes) return;
    try { for (const g of groups) await keepCover(g); } catch (e) { showToast({ text: String(e) }); return; }
    if (await moveToTrash(groups.flatMap((g) => g.filter((p) => p.id !== kept(g)).map((p) => p.id)))) groups = [];
  }

  async function notDuplicates(g: Photo[]) {
    try { await invoke('dismiss_duplicates', { ids: g.map((p) => p.id) }); drop(g); }
    catch (e) { showToast({ text: String(e) }); }
  }

  const name = (p: Photo) => baseName(p.path);
  const folder = (p: Photo) => parentName(p.path);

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

<div class="cleanup">
<div class="top">
  <PageHeader
    title="Clean up"
    subtitle={tab === 'blurry' ? 'Photos that look out of focus, very dark or blown out. Open one to check it, select to trash, or mark them as fine.'
      : loading ? (tab === 'bursts' ? 'Finding the sharpest frame of each burst…' : 'Looking for duplicates…')
      : groups.length ? `${formatCount(groups.length, tab === 'bursts' ? 'burst' : 'group')} · the ${tab === 'bursts' ? 'sharpest frame' : 'best copy'} is picked; click another to keep it instead` : ''}
    tab={null}
  >
    <svelte:fragment slot="actions">
      {#if tab === 'bursts' && groups.length > 1}
        <button class="btn danger" on:click={keepBestEverywhere}>Keep the best of every burst</button>
      {/if}
    </svelte:fragment>
  </PageHeader>
  <div class="tabs" role="tablist" aria-label="Clean up">
    {#each TABS as [id, label]}
      <button role="tab" aria-selected={tab === id} class:active={tab === id} on:click={() => switchTab(id)}>{label}</button>
    {/each}
  </div>
</div>

{#if tab === 'blurry'}
  <div class="grid-pane"><CollectionView view="blurry" header={false} /></div>
{:else}
<div class="dupes">
  {#if !loading && !groups.length}
    <div class="empty">
      <SleepyCat size={120} />
      <p class="empty-title">{tab === 'bursts' ? 'No bursts to sort' : 'No duplicates found'}</p>
      <p class="empty-text">{tab === 'bursts' ? 'Photos taken in quick succession are grouped as bursts; each shows up here with its sharpest frame picked.' : 'Exact copies and near-identical photos show up here. New thumbnails are checked as they are made.'}</p>
    </div>
  {/if}

  {#each groups as g (g[0].id)}
    <section class="group">
      <div class="row" role="radiogroup" aria-label="Copy to keep">
        {#each g as p (p.id)}
          <button class="copy" class:keep={kept(g) === p.id} role="radio" aria-checked={kept(g) === p.id} on:click={() => (keep = { ...keep, [g[0].id]: p.id })}>
            <div class="thumb"><LazyPreview path={p.path} revision={p.source_revision} alt="" /></div>
            <span class="tag">{kept(g) === p.id ? (p.id === g[0].id ? 'Best · Keep' : 'Keep') : 'Trash'}</span>
            <span class="meta" title={p.path}>{name(p)}</span>
            <span class="meta muted">{folder(p)} · {p.width && p.height ? `${p.width}×${p.height} · ` : ''}{formatBytes(p.size)} · {formatDayDateShort(p.mtime)}</span>
          </button>
        {/each}
      </div>
      <div class="actions">
        <button class="btn danger" on:click={() => trashOthers(g)}>{tab === 'bursts' ? 'Keep this frame, trash the rest' : 'Trash the others'}</button>
        <button class="btn" on:click={() => (comparing = g.slice(0, 4))} title="Show side by side with shared zoom">Compare{g.length > 4 ? ' first 4' : ''}</button>
        {#if tab === 'duplicates'}<button class="btn" on:click={() => notDuplicates(g)}>Not duplicates</button>{/if}
      </div>
    </section>
  {/each}
</div>
{/if}
</div>
{#if comparing}
  <CompareView photos={comparing} onClose={() => (comparing = null)} onTrashed={() => void reload()} />
{/if}

<style>
  .cleanup { height: 100%; display: flex; flex-direction: column; min-height: 0; }
  .top { padding: 0 var(--gutter); flex: none; }
  .tabs { display: flex; gap: 24px; border-bottom: 1px solid var(--hairline); }
  .tabs button { background: none; border: 0; border-bottom: 2px solid transparent; margin-bottom: -1px; padding: 0 0 10px; font: inherit; font-size: var(--fs-body); color: var(--muted); cursor: pointer; }
  .tabs button.active { color: var(--text); font-weight: 600; border-bottom-color: var(--accent); }
  .tabs button:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }
  .grid-pane { flex: 1; min-height: 0; display: flex; flex-direction: column; }
  .dupes { flex: 1; min-height: 0; overflow-y: auto; padding: 0 var(--gutter) 48px; }
  .empty { padding: 80px 0; text-align: center; display: flex; flex-direction: column; align-items: center; }
  .empty :global(.cat) { margin-bottom: 14px; }
  .empty-title { font-family: var(--font-round); font-size: 17px; font-weight: 600; color: var(--text); margin: 0 0 6px; }
  .empty-text { font-size: var(--fs-body); color: var(--muted); margin: 0; }
  .group { padding: 20px 0; border-bottom: 1px solid var(--hairline); }
  .row { display: flex; gap: 12px; overflow-x: auto; padding-bottom: 4px; }
  .copy {
    position: relative;
    flex: none;
    width: 200px;
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 0;
    background: none;
    border: none;
    text-align: left;
    font: inherit;
    color: var(--text);
    cursor: pointer;
  }
  .thumb { width: 200px; height: 150px; border-radius: var(--radius-photo); overflow: hidden; outline: 2px solid transparent; outline-offset: 2px; margin-bottom: 6px; }
  .copy:not(.keep) .thumb { opacity: 0.55; }
  .copy.keep .thumb { outline-color: var(--accent); }
  .copy:focus-visible { outline: 2px solid var(--text); outline-offset: 4px; }
  .tag {
    position: absolute;
    left: 8px;
    top: 8px;
    color: #fff;
    font-size: var(--fs-label);
    font-weight: 600;
    text-shadow: 0 0 6px rgba(0, 0, 0, 0.6);
  }
  .meta { font-size: var(--fs-meta); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .muted { color: var(--muted); }
  .actions { display: flex; gap: 8px; margin-top: 14px; }
  .btn {
    height: 36px;
    padding: 0 14px;
    background: var(--bg);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-control);
    font: inherit;
    font-size: var(--fs-body);
    color: var(--text);
    cursor: pointer;
  }
  .btn.danger { color: var(--danger); }
  .btn:hover { background: var(--surface-hover); }
  .btn:focus-visible { outline: 2px solid var(--text); outline-offset: 2px; }
</style>
