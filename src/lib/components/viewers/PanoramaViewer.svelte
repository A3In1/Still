<script lang="ts">
  import { onMount, onDestroy } from 'svelte';
  import { invoke, convertFileSrc } from '@tauri-apps/api/core';
  import type { Viewer } from '@photo-sphere-viewer/core';
  import type { Photo } from '../../types';
  export let photo: Photo;
  /** The lightbox's regular display image, shown in flat mode. */
  export let src: string;
  let container: HTMLDivElement;
  let viewer: Viewer | null = null;
  let flat = false;
  let error = '';
  let disposed = false;

  onMount(async () => {
    try {
      // Loaded on demand so three.js stays out of the startup bundle.
      const [{ Viewer }] = await Promise.all([import('@photo-sphere-viewer/core'), import('@photo-sphere-viewer/core/index.css')]);
      // 8192 is the display cap and well under Apple GPUs' 16k texture limit; HEIC/RAW arrive as converted JPEG.
      const file = await invoke<string>('get_display_image', { path: photo.path, edge: 8192 });
      if (disposed) return;
      viewer = new Viewer({ container, panorama: convertFileSrc(file), navbar: false, loadingTxt: '', mousewheelCtrlKey: false, defaultZoomLvl: 0 });
    } catch (e) {
      error = String(e);
    }
  });
  onDestroy(() => { disposed = true; viewer?.destroy(); });
</script>

<!-- The lightbox's own pan/zoom/click-to-close handlers must not see the sphere's drags and scrolls. -->
<!-- svelte-ignore a11y-no-static-element-interactions -->
<!-- svelte-ignore a11y-click-events-have-key-events -->
<div class="pano" on:pointerdown|stopPropagation on:wheel|stopPropagation on:dblclick|stopPropagation on:click|stopPropagation>
  <div class="sphere" class:hidden={flat} bind:this={container}></div>
  {#if flat}<img {src} alt="Panorama, flat" draggable="false" />{/if}
  <div class="toolbar">
    <button on:click={() => (flat = !flat)} aria-pressed={flat}>{flat ? 'View 360°' : 'View flat'}</button>
  </div>
  {#if error}<p role="status">{error}</p>{/if}
</div>

<style>
  .pano { position: absolute; inset: 0; }
  .sphere { position: absolute; inset: 0; cursor: grab; }
  .sphere.hidden { visibility: hidden; }
  img { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: contain; user-select: none; }
  .toolbar { position: absolute; bottom: 24px; left: 50%; transform: translateX(-50%); z-index: 2; }
  .toolbar button {
    font: inherit; font-size: var(--fs-meta); color: rgba(255, 255, 255, 0.92);
    background: rgba(0, 0, 0, 0.5); border: 1px solid rgba(255, 255, 255, 0.18);
    border-radius: var(--radius-control); padding: 6px 12px; cursor: pointer;
  }
  .toolbar button:hover { background: rgba(0, 0, 0, 0.7); }
  .toolbar button:focus-visible { outline: 2px solid rgba(255, 255, 255, 0.8); outline-offset: 2px; }
  p { position: absolute; bottom: 72px; left: 50%; transform: translateX(-50%); color: white; background: #222; padding: 8px 12px; border-radius: 6px; }
</style>
