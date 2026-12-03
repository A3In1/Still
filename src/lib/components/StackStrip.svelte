<script lang="ts">
  import { invoke, convertFileSrc } from '@tauri-apps/api/core';
  import LazyPreview from './LazyPreview.svelte';
  import { showToast } from '../actions';
  import type { Photo } from '../types';

  /** Frames of the viewed photo's stack (burst or RAW+JPEG). Picking one shows it in the viewer. */
  export let photo: Photo;
  export let onPick: (member: Photo, src: string) => void;

  let members: Photo[] = [];
  let stackId: string | null | undefined = null;
  $: if (photo.stack_id !== stackId) load(photo);

  async function load(p: Photo) {
    stackId = p.stack_id;
    members = [];
    if (!p.stack_id) return;
    try { members = await invoke<Photo[]>('get_stack', { id: p.id }); } catch (e) { console.error(e); }
  }

  async function pick(member: Photo) {
    try {
      const edge = Math.min(4096, Math.round(Math.max(innerWidth, innerHeight) * devicePixelRatio));
      onPick(member, convertFileSrc(await invoke<string>('get_display_image', { path: member.path, edge })));
    } catch {
      onPick(member, convertFileSrc(member.path));
    }
  }

  async function run(command: 'set_stack_cover' | 'unstack') {
    try {
      await invoke(command, { id: photo.id });
      if (command === 'unstack') members = [];
      showToast({ text: command === 'unstack' ? 'Unstacked' : 'Cover changed' });
    } catch (e) { showToast({ text: String(e) }); }
  }
</script>

{#if members.length > 1}
  <div class="strip">
    {#each members as m (m.id)}
      <button class="frame" class:on={m.id === photo.id} aria-label={m.stack_role === 'raw' ? 'RAW file' : 'Frame'} aria-pressed={m.id === photo.id} on:click={() => pick(m)}>
        <LazyPreview path={m.path} revision={m.source_revision} />
        {#if m.stack_role === 'raw'}<span>RAW</span>{/if}
      </button>
    {/each}
    {#if photo.stack_role !== 'cover'}<button class="act" on:click={() => run('set_stack_cover')}>Set as cover</button>{/if}
    <button class="act" on:click={() => run('unstack')}>Unstack</button>
  </div>
{/if}

<style>
  .strip {
    position: absolute;
    left: 50%;
    bottom: 20px;
    transform: translateX(-50%);
    display: flex;
    align-items: center;
    gap: 6px;
    max-width: calc(100% - 32px);
    overflow-x: auto;
    padding: 6px;
    background: rgba(0, 0, 0, 0.55);
    border-radius: 10px;
    z-index: 5;
  }
  .frame {
    position: relative;
    flex: none;
    width: 52px;
    height: 52px;
    padding: 0;
    border: 2px solid transparent;
    border-radius: 6px;
    overflow: hidden;
    background: none;
    cursor: pointer;
  }
  .frame.on { border-color: #fff; }
  .frame:focus-visible, .act:focus-visible { outline: 2px solid #fff; outline-offset: 2px; }
  .frame span {
    position: absolute;
    left: 3px;
    bottom: 2px;
    color: #fff;
    font-size: var(--fs-label);
    font-weight: 600;
    text-shadow: 0 0 4px rgba(0, 0, 0, 0.8);
  }
  .act {
    flex: none;
    height: 32px;
    padding: 0 12px;
    background: rgba(255, 255, 255, 0.12);
    border: none;
    border-radius: var(--radius-control);
    color: #fff;
    font: inherit;
    font-size: var(--fs-meta);
    cursor: pointer;
    white-space: nowrap;
  }
  .act:hover { background: rgba(255, 255, 255, 0.22); }
</style>
