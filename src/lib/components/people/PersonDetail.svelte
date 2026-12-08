<script lang="ts">
  import { tick, onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import PhotoGrid from '../PhotoGrid.svelte';
  import type { Photo } from '../../types';
  import LazyPreview from '../LazyPreview.svelte';
  import Menu from './Menu.svelte';
  import PortraitCrop from './PortraitCrop.svelte';
  import FaceViewer from './FaceViewer.svelte';
  import SplitView from './SplitView.svelte';
  import { batchReview, loadPersonFaces, plural, shortDate, type MenuItem, type PersonCard, type PersonFace } from '../../peopleTypes';

  export let person: PersonCard;
  /** Bumped by the page when people_updated fires so the face list reloads. */
  export let version = 0;
  /** Start with the name field in edit mode (from a card's Rename item). */
  export let editOnOpen = false;
  export let onBack: () => void;
  export let onRename: (name: string) => Promise<void>;
  export let onMerge: () => void;
  export let onHide: () => void;
  export let onReview: () => void;
  /** Faces were removed from this person (optimistic count update + refresh). */
  export let onRemoved: (photoIds: number[]) => void = () => {};
  export let onError: (message: string) => void = () => {};
  /** Some faces became a new person (split); the page reloads people. */
  export let onSplit: () => void = () => {};

  let faces: PersonFace[] = [];
  /** The Photos tab: full photo records, so it uses the app's grid and viewer (info, edit, export…). */
  let photoRecords: Photo[] = [];
  let loading = true;
  let mode: 'photos' | 'faces' = 'photos';
  let shown = 240;
  let selected = new Set<number>();
  let opened: PersonFace | null = null;
  let grid: PhotoGrid;
  let backToFaces = false;
  /** Double-click on a face: the full viewer on its photo, then back to Faces when it closes. */
  async function openFace(face: PersonFace) {
    mode = 'photos';
    backToFaces = true;
    await tick();
    // Not in the grid (e.g. still loading): the plain viewer, which also seeks to a video's frame.
    if (!grid?.openPhoto(face.photo_id)) { mode = 'faces'; backToFaces = false; opened = face; }
  }
  let editing = false;
  let draft = '';
  let nameInput: HTMLInputElement;
  let removing = false;
  let splitting = false;
  async function moveSelectedToNew() {
    if (!selected.size || removing) return;
    removing = true;
    try { await invoke('split_person', { faceIds: [...selected] }); selected = new Set(); onSplit(); }
    catch (e) { onError(String(e)); }
    finally { removing = false; }
  }

  let loadedFor = -1;
  let loadedVersion = -1;
  $: if (person.id !== loadedFor || version !== loadedVersion) void load(person.id, person.id !== loadedFor);
  async function load(id: number, reset: boolean) {
    loadedFor = id; loadedVersion = version;
    if (reset) {
      faces = []; photoRecords = []; loading = true; selected = new Set(); shown = 240; mode = 'photos'; editing = false;
      if (editOnOpen) void startEdit();
    }
    void loadPhotos(id);
    try {
      const result = await loadPersonFaces(id);
      if (loadedFor !== id) return;
      faces = result;
      const present = new Set(result.map(f => f.id));
      selected = new Set([...selected].filter(id => present.has(id)));
    } catch (e) { onError(String(e)); }
    finally { if (loadedFor === id) loading = false; }
  }

  // shortcut: loads up to 10k photos at once; page it like CollectionView if one person gets more.
  async function loadPhotos(id: number) {
    try {
      const result = await invoke<Photo[]>('get_collection', { view: 'person', personId: id, offset: 0, limit: 10000 });
      if (loadedFor === id) photoRecords = result;
    } catch (e) { onError(String(e)); }
  }
  // Edits, favorites and trash from the viewer change the index; show the result.
  onMount(() => {
    let disposed = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let unlisten: (() => void) | undefined;
    listen('index_updated', () => {
      clearTimeout(timer);
      timer = setTimeout(() => { if (!disposed) void loadPhotos(loadedFor); }, 300);
    }).then((un) => { if (disposed) un(); else unlisten = un; }).catch(() => {});
    return () => { disposed = true; clearTimeout(timer); unlisten?.(); };
  });
  $: list = faces;
  $: latest = shortDate(person.latest_taken_at);

  async function startEdit() {
    draft = person.user_named ? person.name : ''; editing = true;
    await tick(); nameInput?.select();
  }
  async function saveName() {
    if (!editing) return;
    const name = draft.trim();
    editing = false;
    if (!name || name === person.name) return;
    try { await onRename(name); } catch (e) { onError(String(e)); }
  }

  function toggle(id: number) {
    if (selected.has(id)) selected.delete(id); else selected.add(id);
    selected = selected;
  }

  async function removeSelected() {
    if (!selected.size || removing) return;
    const ids = [...selected];
    const before = faces;
    const removedPhotos = faces.filter(f => selected.has(f.id)).map(f => f.photo_id);
    faces = faces.filter(f => !selected.has(f.id));
    selected = new Set();
    removing = true;
    try {
      await batchReview(person.id, [], ids);
      onRemoved(removedPhotos);
    } catch (e) { faces = before; onError(String(e)); }
    finally { removing = false; }
  }

  $: menuItems = [
    { label: 'Rename', action: startEdit },
    { label: 'Merge with…', action: onMerge },
    { label: 'Split into two people…', action: () => { if (faces.length > 1) splitting = true; else onError('This person has only one face.'); } },
    { label: 'Review uncertain faces', action: onReview },
    { label: 'Hide from People', action: onHide }
  ] satisfies MenuItem[];
</script>

{#if splitting}<SplitView {person} {faces} {onError} onClose={() => (splitting = false)} onDone={() => { splitting = false; onSplit(); }} />{/if}
{#if opened}<FaceViewer face={opened} onClose={() => opened = null} {onError} />{/if}

{#snippet top()}
  <button class="back" on:click={onBack}>
    <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M15 18l-6-6 6-6" /></svg>
    People
  </button>

  <header>
    <span class="avatar"><PortraitCrop face={person.cover} expand={1.7} alt="" /></span>
    <div class="heading">
      {#if editing}
        <input bind:this={nameInput} bind:value={draft} class="name-input" aria-label="Name"
          on:keydown={(e) => { if (e.key === 'Enter') void saveName(); else if (e.key === 'Escape') { e.stopPropagation(); editing = false; } }}
          on:blur={saveName} />
      {:else}
        <h1><button class="name" class:unnamed={!person.user_named} title={person.user_named ? 'Click to rename' : 'Click to add a name'} on:click={startEdit}>{person.user_named ? person.name : 'Add a name'}</button></h1>
      {/if}
      <p class="meta">{plural(person.photo_count, 'photo')}{latest ? ` · Latest ${latest}` : ''}{person.user_named ? '' : ' · Not named yet'}</p>
    </div>
    <Menu items={menuItems} label={`Options for ${person.name}`} />
  </header>

  <div class="toolbar">
    <div class="tabs" role="tablist">
      <button role="tab" aria-selected={mode === 'photos'} class:active={mode === 'photos'} on:click={() => { mode = 'photos'; selected = new Set(); }}>Photos</button>
      <button role="tab" aria-selected={mode === 'faces'} class:active={mode === 'faces'} on:click={() => mode = 'faces'}>Faces <span>{faces.length}</span></button>
    </div>
    {#if mode === 'faces'}
      <div class="actions">
        {#if selected.size}
          <span class="count">{selected.size} selected</span>
          <button class="link" on:click={() => selected = new Set()}>Clear</button>
          <button class="link" on:click={moveSelectedToNew} disabled={removing}>Move to a new person</button>
          <button class="danger" on:click={removeSelected} disabled={removing}>Not {person.name}</button>
        {:else}
          <span class="count">Select faces that aren’t {person.name}</span>
          <button class="link" on:click={onReview}>Review faces →</button>
        {/if}
      </div>
    {/if}
  </div>

{/snippet}

{#if mode === 'photos' && !loading}
  <div class="detail-grid">
    <PhotoGrid bind:this={grid} photos={photoRecords} view="person" showScrubber={false}
      onViewerClose={() => { if (backToFaces) { backToFaces = false; mode = 'faces'; } }}
      emptyTitle={`No photos of ${person.name} right now`} emptyText="">
      <svelte:fragment slot="header"><div class="detail top">{@render top()}</div></svelte:fragment>
    </PhotoGrid>
  </div>
{:else}
<div class="detail">
{@render top()}
  {#if loading}
    <div class="grid">{#each Array(12) as _}<div class="tile skeleton"></div>{/each}</div>
  {:else if list.length === 0}
    <p class="empty">No photos of {person.name} right now.</p>
  {:else}
    <div class="grid faces">
      {#each list.slice(0, shown) as face (mode + face.id)}
          <button class="tile" class:selected={selected.has(face.id)} aria-pressed={selected.has(face.id)} on:click={() => toggle(face.id)} on:dblclick={() => openFace(face)}>
            <LazyPreview path={face.photo_path} bbox={face.bbox} revision={face.source_revision} frameMs={face.frame_ms} frameSource={face.frame_source} saved={face.thumbnail_b64} alt="Face" />
            <span class="check" aria-hidden="true">
              {#if selected.has(face.id)}<svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M5 12.5 10 17l9-10" /></svg>{/if}
            </span>
          </button>
      {/each}
    </div>
    {#if list.length > shown}
      <div class="more"><button class="link" on:click={() => shown += 240}>Show more ({(list.length - shown).toLocaleString('en-US')})</button></div>
    {/if}
  {/if}
</div>
{/if}

<style>
  .detail { padding: 32px var(--gutter) 64px; }
  /* Photos tab: the shared grid scrolls itself, so this fills the People pane. */
  .detail-grid { height: 100%; display: flex; flex-direction: column; }
  .detail.top { padding: 32px 0 0; }
  .back { display: inline-flex; align-items: center; gap: 4px; padding: 4px 0; margin-bottom: 20px; background: none; border: 0; font: inherit; font-size: var(--fs-body); color: var(--muted); cursor: pointer; }
  .back:hover { color: var(--text); }
  header { display: flex; align-items: center; gap: 24px; }
  .avatar { width: 96px; height: 96px; flex: none; border-radius: 50%; overflow: hidden; background: var(--placeholder); }
  .heading { min-width: 0; flex: 1; }
  header > :global(.menu) { align-self: flex-start; }
  h1 { margin: 0; font-size: var(--fs-title); font-weight: 600; line-height: 1.15; letter-spacing: -0.01em; }
  .name { padding: 0; border: 0; background: none; font: inherit; color: var(--text); cursor: text; text-align: left; }
  .name.unnamed { color: var(--muted); }
  .name-input { font: inherit; font-size: var(--fs-title); font-weight: 600; line-height: 1.15; letter-spacing: -0.01em; color: var(--text); background: none; border: 0; border-bottom: 1px solid var(--text); outline: none; padding: 0; width: min(520px, 100%); }
  .meta { margin: 8px 0 0; font-size: var(--fs-body); color: var(--muted); }
  .toolbar { display: flex; align-items: flex-end; justify-content: space-between; gap: 16px; margin: 28px 0 20px; border-bottom: 1px solid var(--hairline); flex-wrap: wrap; }
  .tabs { display: flex; gap: 28px; }
  .tabs button { background: none; border: 0; border-bottom: 2px solid transparent; margin-bottom: -1px; padding: 0 0 12px; font: inherit; font-size: var(--fs-body); color: var(--muted); cursor: pointer; }
  .tabs button.active { color: var(--accent); font-weight: 500; border-bottom-color: var(--accent); }
  .tabs span { margin-left: 6px; color: var(--muted); font-weight: 400; }
  .actions { display: flex; align-items: center; gap: 14px; padding-bottom: 10px; }
  .count { font-size: var(--fs-meta); color: var(--muted); }
  .link { background: none; border: 0; padding: 0; font: inherit; font-size: var(--fs-meta); color: var(--text); cursor: pointer; }
  .link:hover { text-decoration: underline; }
  .danger { background: none; border: 1px solid var(--hairline); padding: 6px 12px; font: inherit; font-size: var(--fs-meta); color: var(--danger); border-radius: var(--radius-control); cursor: pointer; }
  .danger:hover:not(:disabled) { background: var(--surface-hover); }
  .grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(180px, 1fr)); gap: var(--photo-gap); }
  .grid.faces { grid-template-columns: repeat(auto-fill, minmax(120px, 1fr)); }
  .tile { position: relative; aspect-ratio: 1; padding: 0; border: 0; background: var(--placeholder); cursor: pointer; overflow: hidden; }
  .tile:focus-visible { outline: 2px solid var(--text); outline-offset: 2px; }
  .skeleton { cursor: default; }
  .grid.faces .tile.selected { outline: 2px solid var(--text); outline-offset: -2px; }
  .check { position: absolute; top: 6px; right: 6px; width: 20px; height: 20px; border-radius: 50%; display: none; align-items: center; justify-content: center; background: var(--bg); color: var(--text); border: 1px solid var(--hairline); }
  .grid.faces .tile:hover .check, .tile.selected .check { display: flex; }
  .empty { color: var(--muted); font-size: var(--fs-body); padding: 40px 0; }
  .more { display: flex; justify-content: center; padding: 24px 0; }
</style>
