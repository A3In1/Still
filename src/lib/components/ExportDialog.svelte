<script lang="ts">
  // Export chooser: originals or JPEG, size, location; then a folder picker and a progress bar.
  import { fade } from 'svelte/transition';
  import { onDestroy } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { open } from '@tauri-apps/plugin-dialog';
  import { showToast } from '../actions';
  import { formatCount } from '../utils';
  import type { Photo } from '../types';

  export let photos: Photo[];
  export let onClose: () => void;

  let format: 'original' | 'jpeg' = 'original';
  let edge: number | null = null;
  let stripLocation = false;
  let progress: { done: number; total: number } | null = null;
  let unlisten: (() => void) | undefined;
  onDestroy(() => unlisten?.());

  async function run() {
    const destination = await open({ directory: true, multiple: false, title: 'Export to folder' });
    if (typeof destination !== 'string') return;
    progress = { done: 0, total: photos.length };
    unlisten = await listen<{ done: number; total: number }>('export_progress', (e) => (progress = e.payload));
    try {
      const report = await invoke<{ paths: string[]; errors: string[] }>('export_photos', {
        ids: photos.map((p) => p.id),
        destination,
        options: { format, edge: format === 'jpeg' ? edge : null, strip_location: stripLocation }
      });
      if (report.errors.length) console.error(report.errors);
      const text = `Exported ${formatCount(report.paths.length, 'file')}`;
      showToast({ text: report.errors.length ? `${text} · ${report.errors.length} failed: ${report.errors[0]}` : text });
    } catch (e) {
      showToast({ text: String(e) });
    }
    onClose();
  }

  function cancel() {
    if (progress) void invoke('cancel_export');
    else onClose();
  }
</script>

<svelte:window on:keydown={(e) => { if (e.key === 'Escape') { e.stopPropagation(); cancel(); } }} />

<!-- svelte-ignore a11y-click-events-have-key-events -->
<!-- svelte-ignore a11y-no-static-element-interactions -->
<div class="overlay" transition:fade={{ duration: 120 }} on:click|self={() => !progress && onClose()}>
  <div class="panel" role="dialog" aria-modal="true" aria-label="Export">
    <header>
      <h2>Export {formatCount(photos.length, 'item')}</h2>
      <p>Files are copied to a folder you choose. Existing files are never overwritten.</p>
    </header>
    <fieldset disabled={!!progress}>
      <label><input type="radio" bind:group={format} value="original" /> Originals <span class="hint">exact files; Live Photos bring their video</span></label>
      <label><input type="radio" bind:group={format} value="jpeg" /> JPEG <span class="hint">converts HEIC, RAW and others; videos stay as they are</span></label>
      {#if format === 'jpeg'}
        <div class="sizes">
          <label><input type="radio" bind:group={edge} value={null} /> Full size</label>
          <label><input type="radio" bind:group={edge} value={2048} /> 2048 px</label>
        </div>
      {/if}
      <label class="check"><input type="checkbox" bind:checked={stripLocation} /> Remove location</label>
    </fieldset>
    {#if progress}
      <div class="progress" role="progressbar" aria-valuemin={0} aria-valuemax={progress.total} aria-valuenow={progress.done}>
        <div style="width: {(100 * progress.done) / Math.max(1, progress.total)}%"></div>
      </div>
      <p class="status">{progress.done.toLocaleString('en-US')} of {progress.total.toLocaleString('en-US')}</p>
    {/if}
    <footer>
      <button class="secondary" on:click={cancel}>{progress ? 'Stop' : 'Cancel'}</button>
      <button class="primary" disabled={!!progress} on:click={run}>Choose folder…</button>
    </footer>
  </div>
</div>

<style>
  .overlay { position: fixed; inset: 0; background: var(--overlay); z-index: 1100; display: flex; align-items: center; justify-content: center; padding: 16px; }
  .panel { background: var(--bg); color: var(--text); border: 1px solid var(--hairline); width: min(440px, 100%); border-radius: var(--radius-control); font-family: var(--font); }
  header { padding: 22px 22px 8px; }
  h2 { margin: 0; font-size: 18px; font-weight: 600; }
  header p, .status { margin: 6px 0 0; font-size: var(--fs-meta); color: var(--muted); }
  fieldset { border: 0; margin: 0; padding: 8px 22px 16px; display: flex; flex-direction: column; gap: 10px; font-size: var(--fs-body); }
  label { display: flex; align-items: baseline; gap: 8px; cursor: pointer; }
  .hint { font-size: var(--fs-label); color: var(--muted); }
  .sizes { display: flex; gap: 18px; padding-left: 24px; }
  .check { margin-top: 4px; }
  .progress { margin: 0 22px; height: 4px; background: var(--surface-hover); border-radius: 2px; overflow: hidden; }
  .progress div { height: 100%; background: var(--text); transition: width 0.2s; }
  .status { padding: 0 22px 12px; }
  footer { border-top: 1px solid var(--hairline); padding: 12px 22px; display: flex; justify-content: flex-end; gap: 8px; }
  button { padding: 7px 14px; font: inherit; font-size: var(--fs-body); border-radius: var(--radius-control); cursor: pointer; border: 1px solid var(--hairline); }
  .secondary { background: none; color: var(--text); }
  .secondary:hover { background: var(--surface-hover); }
  .primary { background: var(--text); color: var(--bg); border-color: var(--text); }
  .primary:disabled { opacity: 0.5; cursor: default; }
</style>
