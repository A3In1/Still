<script lang="ts">
  // Full-screen slideshow driven by its host: it shows `photo`, and calls onNext when it is time to move on.
  // Host usage over a plain list:
  //   {#if show}<Slideshow photo={items[i]} next={items[i + 1]} hasNext={i < items.length - 1}
  //     onNext={() => i++} onPrev={() => (i = Math.max(0, i - 1))} onExit={() => (show = false)} />{/if}
  import { videoSource } from '../videoSource';
  import { onMount, onDestroy } from 'svelte';
  import { fade } from 'svelte/transition';
  import { invoke, convertFileSrc } from '@tauri-apps/api/core';
  import { getCurrentWindow } from '@tauri-apps/api/window';
  import type { Photo } from '../types';

  export let photo: Photo;
  /** The item after `photo`, preloaded so its crossfade doesn't flash. Hosts that prefetch themselves can omit it. */
  export let next: Photo | undefined = undefined;
  export let hasNext: boolean;
  export let onNext: () => void;
  export let onPrev: () => void;
  export let onExit: () => void;

  const INTERVALS = [3, 5, 10];
  let interval = 5;
  try { interval = INTERVALS.find((s) => String(s) === localStorage.getItem('slideshowInterval')) ?? 5; } catch {}
  let paused = false;
  let slide: { key: number; src: string; video: boolean } | null = null;
  let video: HTMLVideoElement | undefined;
  let timer: ReturnType<typeof setTimeout>;
  let idle: ReturnType<typeof setTimeout>;
  let showControls = true;
  let request = 0;
  let wasFullscreen = true;

  // Same edge as the grid's lightbox prefetch, so both hit one cache entry.
  const displayEdge = () => Math.min(4096, Math.round(Math.max(innerWidth, innerHeight) * devicePixelRatio));

  async function source(p: Photo): Promise<string> {
    if (p.media_type === 'video') return convertFileSrc(`video/${p.id}`, 'gmedia');
    if (p.media_subtype === 'animated') return convertFileSrc(p.path);
    // Live Photos resolve to their still here.
    try { return convertFileSrc(await invoke<string>('get_display_image', { path: p.path, edge: displayEdge() })); }
    catch { return convertFileSrc(p.path); }
  }

  async function decoded(src: string) {
    const img = new Image();
    img.src = src;
    await img.decode().catch(() => {});
  }

  async function show(p: Photo) {
    const token = ++request;
    clearTimeout(timer);
    const src = await source(p);
    if (p.media_type !== 'video') await decoded(src);
    if (token !== request) return;
    video?.pause();
    video = undefined;
    slide = { key: p.id, src, video: p.media_type === 'video' };
    schedule();
    if (next && next.media_type !== 'video') source(next).then(decoded);
  }
  $: show(photo);

  function schedule() {
    clearTimeout(timer);
    if (!paused && slide && !slide.video) timer = setTimeout(advance, interval * 1000);
  }
  function advance() {
    if (hasNext) onNext();
    else { paused = true; video?.pause(); }
  }
  function togglePause() {
    paused = !paused;
    if (video) { if (paused) video.pause(); else start(); }
    schedule();
  }
  // WKWebView refuses unmuted autoplay without a fresh gesture; retry muted so the clip still plays.
  async function start() {
    if (!video || paused) return;
    try { await video.play(); }
    catch { video.muted = true; video.play().catch(() => advance()); }
  }
  function setInterval_(s: number) {
    interval = s;
    try { localStorage.setItem('slideshowInterval', String(s)); } catch {}
    schedule();
  }
  function wake() {
    showControls = true;
    clearTimeout(idle);
    idle = setTimeout(() => (showControls = false), 2500);
  }

  onMount(async () => {
    wake();
    try {
      const win = getCurrentWindow();
      wasFullscreen = await win.isFullscreen();
      if (!wasFullscreen) await win.setFullscreen(true);
    } catch (e) { console.error('Fullscreen failed:', e); }
  });
  onDestroy(() => {
    request++;
    clearTimeout(timer);
    clearTimeout(idle);
    if (!wasFullscreen) getCurrentWindow().setFullscreen(false).catch(() => {});
  });

  function key(e: KeyboardEvent) {
    if (e.metaKey || e.ctrlKey || e.altKey || (e.target as HTMLElement).closest?.('input,textarea')) return;
    const actions: Record<string, () => void> = { Escape: onExit, ' ': togglePause, ArrowRight: onNext, ArrowLeft: onPrev };
    const action = actions[e.key];
    if (!action) return;
    e.preventDefault();
    // Keep the lightbox and media viewers underneath from acting on the same key.
    e.stopImmediatePropagation();
    action();
    wake();
  }
</script>

<svelte:window on:keydown={key} />

<!-- svelte-ignore a11y-no-static-element-interactions -->
<div class="slideshow" class:idle={!showControls} role="dialog" aria-modal="true" aria-label="Slideshow" tabindex="-1" on:mousemove={wake}>
  {#if slide}
    {#key slide.key}
      <div class="slide" transition:fade={{ duration: 700 }}>
        {#if slide.video}
          <!-- svelte-ignore a11y-media-has-caption -->
          <video use:videoSource={slide.src} playsinline on:loadeddata={(e) => { video = e.currentTarget; start(); }} on:ended={(e) => e.currentTarget === video && advance()} on:error={advance}></video>
        {:else}
          <img src={slide.src} alt="" draggable="false" />
        {/if}
      </div>
    {/key}
  {/if}

  <div class="controls" class:hidden={!showControls}>
    <button on:click={onPrev} title="Previous (←)" aria-label="Previous">
      <svg viewBox="0 0 24 24" width="20" height="20" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"><polyline points="15 18 9 12 15 6"/></svg>
    </button>
    <button on:click={togglePause} title={paused ? 'Play (Space)' : 'Pause (Space)'} aria-label={paused ? 'Play' : 'Pause'}>
      {#if paused}
        <svg viewBox="0 0 24 24" width="20" height="20" fill="currentColor"><path d="M8 5v14l11-7z"/></svg>
      {:else}
        <svg viewBox="0 0 24 24" width="20" height="20" fill="currentColor"><rect x="6" y="5" width="4" height="14"/><rect x="14" y="5" width="4" height="14"/></svg>
      {/if}
    </button>
    <button on:click={onNext} title="Next (→)" aria-label="Next">
      <svg viewBox="0 0 24 24" width="20" height="20" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"><polyline points="9 18 15 12 9 6"/></svg>
    </button>
    <select aria-label="Seconds per photo" value={interval} on:change={(e) => setInterval_(Number(e.currentTarget.value))}>
      {#each INTERVALS as s}<option value={s}>{s} s</option>{/each}
    </select>
    <button on:click={onExit} title="Exit (Esc)" aria-label="Exit slideshow">
      <svg viewBox="0 0 24 24" width="20" height="20" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"><line x1="18" y1="6" x2="6" y2="18"/><line x1="6" y1="6" x2="18" y2="18"/></svg>
    </button>
  </div>
</div>

<style>
  .slideshow { position: fixed; inset: 0; z-index: 1100; background: #000; color: rgba(255, 255, 255, 0.92); font-family: var(--font); }
  .slideshow.idle { cursor: none; }
  .slide { position: absolute; inset: 0; display: flex; align-items: center; justify-content: center; }
  .slide img, .slide video { max-width: 100%; max-height: 100%; object-fit: contain; user-select: none; outline: none; }
  .controls {
    position: absolute; bottom: 28px; left: 50%; transform: translateX(-50%);
    display: flex; gap: 4px; align-items: center; padding: 6px;
    background: rgba(0, 0, 0, 0.55); border-radius: 10px; transition: opacity 0.3s ease;
  }
  .controls.hidden { opacity: 0; pointer-events: none; }
  button, select { font: inherit; font-size: var(--fs-meta); color: inherit; background: none; border: 0; border-radius: var(--radius-control); cursor: pointer; }
  button { width: 40px; height: 40px; display: flex; align-items: center; justify-content: center; }
  select { appearance: none; height: 32px; padding: 0 6px; }
  option { color: initial; }
  button:hover, select:hover { background: rgba(255, 255, 255, 0.1); }
  button:focus-visible, select:focus-visible { outline: 2px solid rgba(255, 255, 255, 0.8); outline-offset: 2px; }
</style>
