<script lang="ts">
  import { baseName, modKey } from '$lib/platform';
  // Compare 2–4 photos side by side. Zoom and pan are shared, so the same spot is shown in every
  // photo (pinch or ⌘-scroll to zoom, drag or scroll to pan, double-click for 1:1-ish).
  import { onMount } from 'svelte';
  import { invoke, convertFileSrc } from '@tauri-apps/api/core';
  import { fade } from 'svelte/transition';
  import { moveToTrash } from '../actions';
  import { formatBytes, formatDayDateShort } from '../utils';
  import type { Photo } from '../types';

  export let photos: Photo[];
  export let onClose: () => void;
  /** These photos went to the Trash from here. */
  export let onTrashed: (ids: number[]) => void = () => {};

  let shown = photos.slice(0, 4);
  let srcs: Record<number, string> = {};
  let z = 1;
  let x = 0;
  let y = 0;
  let drag: { px: number; py: number; x: number; y: number } | null = null;

  // Same size the viewer asks for, so both share the display cache.
  const edge = () => Math.min(4096, Math.round(Math.max(innerWidth, innerHeight) * devicePixelRatio));
  onMount(() => {
    for (const p of shown) {
      invoke<string>('get_display_image', { path: p.path, edge: edge() })
        .then((file) => (srcs = { ...srcs, [p.id]: convertFileSrc(file) }))
        .catch(() => (srcs = { ...srcs, [p.id]: convertFileSrc(p.path) }));
    }
  });

  /** Zooms to `next`, keeping the point under the pointer (offset from the pane centre) in place. */
  function zoomTo(next: number, px = 0, py = 0) {
    const nz = Math.max(1, Math.min(8, next));
    const r = nz / z;
    x = px - (px - x) * r;
    y = py - (py - y) * r;
    z = nz;
    if (z === 1) { x = 0; y = 0; }
  }
  const centre = (e: { clientX: number; clientY: number; currentTarget: EventTarget | null }) => {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    return [e.clientX - r.left - r.width / 2, e.clientY - r.top - r.height / 2];
  };
  function wheel(e: WheelEvent) {
    e.preventDefault();
    if (e.ctrlKey || e.metaKey) { const [px, py] = centre(e); zoomTo(z * Math.exp(-e.deltaY * 0.01), px, py); }
    else if (z > 1) { x -= e.deltaX; y -= e.deltaY; }
  }
  /** WebKit trackpad pinch. */
  function pinch(node: HTMLElement) {
    let base = 1;
    const start = (e: Event) => { e.preventDefault(); base = z; };
    const change = (e: Event) => {
      e.preventDefault();
      const g = e as Event & { scale: number; clientX: number; clientY: number };
      const [px, py] = centre({ clientX: g.clientX, clientY: g.clientY, currentTarget: node });
      zoomTo(base * g.scale, px, py);
    };
    node.addEventListener('gesturestart', start);
    node.addEventListener('gesturechange', change);
    node.addEventListener('wheel', wheel, { passive: false });
    return { destroy() { node.removeEventListener('gesturestart', start); node.removeEventListener('gesturechange', change); node.removeEventListener('wheel', wheel); } };
  }

  async function trash(ids: number[]) {
    if (!ids.length || !(await moveToTrash(ids))) return;
    onTrashed(ids);
    shown = shown.filter((p) => !ids.includes(p.id));
    if (shown.length < 2) onClose();
  }
  const name = (p: Photo) => baseName(p.path);
</script>

<svelte:window on:keydown={(e) => {
  if (e.key === 'Escape') { e.stopPropagation(); onClose(); }
  else if (e.key === '0') zoomTo(1);
}} on:pointerup={() => (drag = null)} />

<div class="compare" role="dialog" aria-modal="true" aria-label="Compare photos" transition:fade={{ duration: 120 }}>
  <div class="bar">
    <button class="icon" on:click={onClose} aria-label="Close (Esc)" title="Close (Esc)">
      <svg viewBox="0 0 24 24" width="20" height="20" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"><path d="M18 6 6 18M6 6l12 12" /></svg>
    </button>
    <span class="title">Compare {shown.length} photos</span>
    <span class="hint">Pinch or {modKey}-scroll to zoom all · drag to pan · double-click to zoom in</span>
    {#if z > 1}<button class="text" on:click={() => zoomTo(1)}>Fit (0)</button>{/if}
  </div>

  <div class="panes" style="grid-template-columns: repeat({shown.length === 4 ? 2 : shown.length}, minmax(0, 1fr))">
    {#each shown as p (p.id)}
      <figure>
        <!-- svelte-ignore a11y-no-static-element-interactions -->
        <div class="stage" use:pinch class:grab={z > 1}
          on:pointerdown={(e) => { if (z > 1) drag = { px: e.clientX, py: e.clientY, x, y }; }}
          on:pointermove={(e) => { if (drag) { x = drag.x + e.clientX - drag.px; y = drag.y + e.clientY - drag.py; } }}
          on:dblclick={(e) => { const [px, py] = centre(e); zoomTo(z > 1 ? 1 : 3, px, py); }}>
          {#if srcs[p.id]}
            <img src={srcs[p.id]} alt={name(p)} draggable="false" style="transform: translate({x}px, {y}px) scale({z})" />
          {:else}<span class="loading">Loading…</span>{/if}
        </div>
        <figcaption>
          <div class="meta">
            <span class="name" title={p.path}>{name(p)}</span>
            <span class="muted">{p.width && p.height ? `${p.width}×${p.height} · ` : ''}{formatBytes(p.size)} · {formatDayDateShort(p.mtime)}</span>
          </div>
          <button class="text" on:click={() => trash(shown.filter((o) => o.id !== p.id).map((o) => o.id))} title="Move the other photos to the Trash">Keep only this</button>
          <button class="icon danger" on:click={() => trash([p.id])} aria-label="Move to Trash" title="Move to Trash">
            <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"><path d="M3 6h18M19 6l-1 14H6L5 6M10 11v6M14 11v6M9 6V4h6v2" /></svg>
          </button>
        </figcaption>
      </figure>
    {/each}
  </div>
</div>

<style>
  .compare { position: fixed; inset: 0; z-index: 1050; background: var(--viewer-bg); color: rgba(255, 255, 255, 0.92); display: flex; flex-direction: column; font-family: var(--font); font-size: var(--fs-body); }
  .bar { display: flex; align-items: center; gap: 12px; padding: 10px 14px; border-bottom: 1px solid rgba(255, 255, 255, 0.08); }
  .title { font-weight: 600; }
  .hint { color: rgba(255, 255, 255, 0.5); font-size: var(--fs-meta); margin-right: auto; }
  .panes { flex: 1; min-height: 0; display: grid; gap: 2px; background: rgba(255, 255, 255, 0.06); }
  figure { margin: 0; display: flex; flex-direction: column; min-height: 0; min-width: 0; background: var(--viewer-bg); }
  .stage { flex: 1; min-height: 0; overflow: hidden; display: flex; align-items: center; justify-content: center; touch-action: none; user-select: none; }
  .stage.grab { cursor: grab; }
  img { max-width: 100%; max-height: 100%; object-fit: contain; transform-origin: center; will-change: transform; }
  .loading { color: rgba(255, 255, 255, 0.5); }
  figcaption { display: flex; align-items: center; gap: 8px; padding: 8px 12px; }
  .meta { flex: 1; min-width: 0; display: flex; flex-direction: column; }
  .name { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .muted { color: rgba(255, 255, 255, 0.55); font-size: var(--fs-meta); }
  button { font: inherit; color: inherit; background: none; border: 0; cursor: pointer; border-radius: var(--radius-control); }
  .icon { width: 34px; height: 34px; display: inline-flex; align-items: center; justify-content: center; }
  .text { height: 30px; padding: 0 10px; border: 1px solid rgba(255, 255, 255, 0.2); }
  button:hover { background: rgba(255, 255, 255, 0.1); }
  .danger:hover { color: var(--danger); }
  button:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }
</style>
