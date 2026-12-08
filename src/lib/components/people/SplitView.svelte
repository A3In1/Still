<script lang="ts">
  // Split a person: the app suggests the two most different groups of faces; the user moves any
  // face across with a click, then the right-hand side becomes a new person.
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { fade } from 'svelte/transition';
  import LazyPreview from '../LazyPreview.svelte';
  import type { PersonCard, PersonFace } from '../../peopleTypes';

  export let person: PersonCard;
  export let faces: PersonFace[];
  export let onClose: () => void;
  export let onDone: (newPersonId: number) => void;
  export let onError: (message: string) => void = () => {};

  let right = new Set<number>();
  let loading = true;
  let saving = false;

  onMount(async () => {
    try {
      const [, b] = await invoke<number[][]>('suggest_split', { personId: person.id });
      right = new Set(b);
    } catch (e) { onError(String(e)); }
    finally { loading = false; }
  });

  $: left = faces.filter((f) => !right.has(f.id));
  $: moved = faces.filter((f) => right.has(f.id));
  function flip(id: number) {
    const next = new Set(right);
    if (next.has(id)) next.delete(id); else next.add(id);
    right = next;
  }

  async function save() {
    if (!moved.length || !left.length || saving) return;
    saving = true;
    try { onDone(await invoke<number>('split_person', { faceIds: moved.map((f) => f.id) })); }
    catch (e) { onError(String(e)); saving = false; }
  }
</script>

<svelte:window on:keydown={(e) => { if (e.key === 'Escape') { e.stopPropagation(); onClose(); } }} />

<div class="backdrop" transition:fade={{ duration: 120 }} role="presentation" on:click|self={onClose}>
  <div class="dialog" role="dialog" aria-modal="true" aria-labelledby="split-title">
    <header>
      <h2 id="split-title">Split {person.user_named ? person.name : 'this person'}</h2>
      <p>{loading ? 'Finding the two most different groups of faces…' : 'Click a face to move it to the other side. The right side becomes a new person.'}</p>
    </header>

    <div class="columns">
      {#each [{ title: person.user_named ? person.name : 'Stays', list: left }, { title: 'New person', list: moved }] as col, i}
        <section aria-label={col.title}>
          <h3>{col.title} <span>{col.list.length}</span></h3>
          <div class="faces">
            {#each col.list as face (face.id)}
              <button class="face" title={i === 0 ? 'Move to the new person' : `Move back to ${person.user_named ? person.name : 'the first group'}`} on:click={() => flip(face.id)}>
                <LazyPreview path={face.photo_path} bbox={face.bbox} revision={face.source_revision} frameMs={face.frame_ms} frameSource={face.frame_source} saved={face.thumbnail_b64} alt="Face" />
              </button>
            {/each}
            {#if !loading && !col.list.length}<p class="empty">{i === 0 ? 'Keep at least one face here.' : 'Click faces on the left to move them here.'}</p>{/if}
          </div>
        </section>
      {/each}
    </div>

    <footer>
      <button class="btn" on:click={onClose}>Cancel</button>
      <button class="btn primary" disabled={loading || saving || !moved.length || !left.length} on:click={save}>
        {saving ? 'Splitting…' : `Make ${moved.length === 1 ? 'this face' : `these ${moved.length} faces`} a new person`}
      </button>
    </footer>
  </div>
</div>

<style>
  .backdrop { position: fixed; inset: 0; z-index: 1000; background: var(--overlay); display: flex; align-items: center; justify-content: center; padding: 24px; }
  .dialog { width: min(1040px, 100%); max-height: 100%; display: flex; flex-direction: column; background: var(--bg); color: var(--text); border-radius: 12px; border: 1px solid var(--hairline); box-shadow: 0 24px 60px rgba(0, 0, 0, 0.3); font-family: var(--font); }
  header { padding: 20px 24px 12px; }
  h2 { margin: 0; font-size: 20px; font-weight: 700; }
  header p { margin: 6px 0 0; font-size: var(--fs-body); color: var(--muted); }
  .columns { flex: 1; min-height: 0; display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 1px; background: var(--hairline); border-block: 1px solid var(--hairline); }
  section { background: var(--bg); display: flex; flex-direction: column; min-height: 0; }
  h3 { margin: 0; padding: 12px 16px 8px; font-size: var(--fs-body); font-weight: 600; }
  h3 span { color: var(--muted); font-weight: 400; margin-left: 4px; }
  .faces { flex: 1; overflow-y: auto; padding: 4px 16px 16px; display: grid; grid-template-columns: repeat(auto-fill, minmax(84px, 1fr)); gap: 6px; align-content: start; min-height: 240px; max-height: 56vh; }
  .face { aspect-ratio: 1; padding: 0; border: 0; border-radius: 50%; overflow: hidden; background: var(--placeholder); cursor: pointer; }
  .face:hover { outline: 2px solid var(--accent); outline-offset: 1px; }
  .face:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }
  .empty { grid-column: 1 / -1; color: var(--muted); font-size: var(--fs-body); margin: 20px 0; text-align: center; }
  footer { display: flex; justify-content: flex-end; gap: 8px; padding: 14px 24px; }
  .btn { height: 34px; padding: 0 14px; border-radius: var(--radius-control); border: 1px solid var(--hairline); background: var(--bg); color: var(--text); font: inherit; font-size: var(--fs-body); cursor: pointer; }
  .btn:hover:not(:disabled) { background: var(--surface-hover); }
  .btn.primary { background: var(--accent); border-color: transparent; color: var(--on-accent); font-weight: 600; }
  .btn.primary:hover:not(:disabled) { filter: brightness(1.08); background: var(--accent); }
  .btn:disabled { opacity: 0.5; cursor: default; }
</style>
