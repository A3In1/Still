<script lang="ts">
  import { baseName, revealLabel } from '$lib/platform';
  // Folders: browse the library the way it sits on disk. Subfolders show as cards (newest first);
  // below them, every photo in this folder and its subfolders, in the shared grid.
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { onMount } from 'svelte';
  import { revealItemInDir } from '@tauri-apps/plugin-opener';
  import CollectionView from './CollectionView.svelte';
  import LazyPreview from './LazyPreview.svelte';
  import { formatCount, formatDayDateShort } from '../utils';
  import type { Photo } from '../types';

  type FolderCard = { path: string; name: string; count: number; latest: number; cover: Photo | null };

  let roots: FolderCard[] = [];
  let children: FolderCard[] = [];
  /** null: the list of library folders (only when there is more than one). */
  let current: string | null = null;
  let error = '';

  $: root = roots.find((r) => current === r.path || current?.startsWith(r.path + '/')) ?? null;
  // Breadcrumb from the library folder down to the current one.
  $: crumbs = root && current
    ? [root.path, ...current.slice(root.path.length).split('/').filter(Boolean).map((_, i, parts) => root!.path + '/' + parts.slice(0, i + 1).join('/'))]
    : [];
  const nameOf = baseName;

  async function loadRoots() {
    try {
      roots = await invoke<FolderCard[]>('get_folders', { parent: null });
      if (current === null && roots.length === 1) current = roots[0].path;
    } catch (e) { error = String(e); }
  }
  let childGen = 0;
  async function loadChildren(path: string | null) {
    const gen = ++childGen;
    try {
      const list = path === null ? roots : await invoke<FolderCard[]>('get_folders', { parent: path });
      if (gen === childGen) children = list;
    } catch (e) { if (gen === childGen) error = String(e); }
  }
  $: { roots; void loadChildren(current); }

  onMount(() => {
    let disposed = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let unlisten: (() => void) | undefined;
    void loadRoots();
    listen('index_updated', () => {
      clearTimeout(timer);
      timer = setTimeout(() => { if (!disposed) void loadRoots(); }, 400); // new roots re-run loadChildren
    }).then((un) => { if (disposed) un(); else unlisten = un; }).catch(() => {});
    return () => { disposed = true; clearTimeout(timer); unlisten?.(); };
  });
</script>

{#if current === null}
  <div class="top-level">
    <h1>Folders</h1>
    {#if error}<p class="error" role="alert">{error}</p>{/if}
    <div class="cards">
      {#each children as f (f.path)}
        <button class="card" on:click={() => (current = f.path)}>
          <span class="cover">{#if f.cover}<LazyPreview path={f.cover.path} revision={f.cover.source_revision} alt="" />{/if}</span>
          <span class="name">{f.name}</span>
          <span class="sub">{formatCount(f.count, 'item')} · {formatDayDateShort(f.latest)}</span>
        </button>
      {/each}
    </div>
  </div>
{:else}
  {#key current}
    <CollectionView view="folder" folder={current}>
      <svelte:fragment slot="header" let:count let:more>
        <div class="head">
          <nav class="crumbs" aria-label="Folder path">
            {#if roots.length > 1}<button class="crumb" on:click={() => (current = null)}>Folders</button><span class="sep" aria-hidden="true">›</span>{/if}
            {#each crumbs as c, i (c)}
              {#if i}<span class="sep" aria-hidden="true">›</span>{/if}
              {#if i === crumbs.length - 1}<span class="crumb here" aria-current="page">{nameOf(c)}</span>
              {:else}<button class="crumb" on:click={() => (current = c)}>{nameOf(c)}</button>{/if}
            {/each}
          </nav>
          <div class="title-row">
            <div>
              <h1>{nameOf(current ?? '')}</h1>
              <p class="subtitle">{more ? 'More than ' : ''}{formatCount(count, 'item')}{children.length ? ` · ${formatCount(children.length, 'folder')}` : ''}</p>
            </div>
            <button class="btn" on:click={() => current && revealItemInDir(current)}>{revealLabel}</button>
          </div>
          {#if error}<p class="error" role="alert">{error}</p>{/if}
          {#if children.length}
            <div class="cards">
              {#each children as f (f.path)}
                <button class="card" on:click={() => (current = f.path)}>
                  <span class="cover">{#if f.cover}<LazyPreview path={f.cover.path} revision={f.cover.source_revision} alt="" />{/if}</span>
                  <span class="name">{f.name}</span>
                  <span class="sub">{formatCount(f.count, 'item')} · {formatDayDateShort(f.latest)}</span>
                </button>
              {/each}
            </div>
          {/if}
        </div>
      </svelte:fragment>
    </CollectionView>
  {/key}
{/if}

<style>
  .top-level { height: 100%; overflow-y: auto; padding: 22px var(--gutter) 48px; box-sizing: border-box; }
  .head { padding-top: 18px; margin-bottom: 18px; }
  h1 { margin: 0; font-size: var(--fs-title); font-weight: 700; letter-spacing: -0.02em; color: var(--text); }
  .crumbs { display: flex; align-items: center; gap: 6px; margin-bottom: 8px; font-size: var(--fs-meta); color: var(--muted); flex-wrap: wrap; }
  .crumb { background: none; border: 0; padding: 2px 0; font: inherit; color: var(--muted); cursor: pointer; }
  .crumb:hover { color: var(--text); }
  .crumb.here { color: var(--text); font-weight: 600; cursor: default; }
  .sep { opacity: 0.6; }
  .title-row { display: flex; align-items: flex-end; justify-content: space-between; gap: 16px; }
  .subtitle { margin: 4px 0 0; font-size: var(--fs-body); color: var(--muted); }
  .btn { height: 30px; padding: 0 12px; border-radius: var(--radius-control); border: 1px solid var(--hairline); background: var(--bg); color: var(--text); font: inherit; font-size: var(--fs-body); cursor: pointer; white-space: nowrap; }
  .btn:hover { background: var(--surface-hover); }
  .cards { display: grid; grid-template-columns: repeat(auto-fill, minmax(150px, 1fr)); gap: 16px 14px; margin-top: 18px; }
  .card { display: flex; flex-direction: column; gap: 3px; padding: 0; border: 0; background: none; text-align: left; font: inherit; color: var(--text); cursor: pointer; min-width: 0; }
  .cover { aspect-ratio: 1; border-radius: var(--radius-photo); transition: transform 0.25s var(--spring), box-shadow 0.25s; overflow: hidden; background: var(--placeholder); margin-bottom: 4px; display: block; }
  .card:hover .cover { transform: translateY(-3px); box-shadow: var(--shadow-soft); }
  .card:active .cover { transform: scale(0.97); }
  .card:focus-visible .cover { outline: 2px solid var(--accent); outline-offset: 2px; }
  .name { font-size: var(--fs-body); font-weight: 600; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .sub { font-size: var(--fs-meta); color: var(--muted); }
  .error { color: var(--danger); font-size: var(--fs-body); }
</style>
