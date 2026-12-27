<script lang="ts">
  import { revealLabel } from '$lib/platform';
  import { onDestroy, tick } from 'svelte';
  import { fade, scale } from 'svelte/transition';
  import { cubicOut } from 'svelte/easing';
  import { convertFileSrc } from '@tauri-apps/api/core';
  import { revealItemInDir } from '@tauri-apps/plugin-opener';
  import LiveViewer from './viewers/LiveViewer.svelte';
  import AnimatedViewer from './viewers/AnimatedViewer.svelte';
  import VideoViewer from './viewers/VideoViewer.svelte';
  import PanoramaViewer from './viewers/PanoramaViewer.svelte';
  import Slideshow from './Slideshow.svelte';
  import InfoPanel from './InfoPanel.svelte';
  import StackStrip from './StackStrip.svelte';
  import PhotoEditor from './PhotoEditor.svelte';
  import ExportDialog from './ExportDialog.svelte';
  import { setFlag, moveToTrash, restoreFromTrash, deletePermanently, canEdit } from '../actions';
  import type { Photo } from '../types';

  export let photo: Photo;
  export let index: number;
  export let total: number;
  export let mediaSrc: string;
  export let onClose: () => void;
  export let onPrev: () => void;
  export let onNext: () => void;
  export let onDelete: (photo: Photo) => void;
  export let onUpdated: (photo: Photo) => void;
  /** The file changed on disk (edited in place); the host should reload the shown image. */
  export let onEdited: () => void = () => {};

  let showInfo = false;
  let slideshow = false;
  let editing = false;
  let exporting = false;
  $: editable = canEdit(photo);
  const reducedMotion = typeof matchMedia !== 'undefined' && matchMedia('(prefers-reduced-motion: reduce)').matches;
  const motion = (ms: number) => (reducedMotion ? 0 : ms);
  let showControls = true;
  let controlsTimeout: ReturnType<typeof setTimeout>;
  let bar: HTMLDivElement;
  let stage: HTMLDivElement;
  let moreBtn: HTMLButtonElement;
  let menu: HTMLDivElement;
  let menuOpen = false;
  /** Which edge the pointer is near; that side's arrow shows. */
  let hoverSide: 'left' | 'right' | null = null;
  const PANEL_W = 360;
  // The panel's width grows from 0, so the photo is pushed aside rather than covered.
  const push = (_: Element) => ({ duration: motion(200), easing: cubicOut, css: (t: number) => `width: ${t * PANEL_W}px` });

  // Rendered transform eases toward the target one; input only ever changes the target.
  let zoom = 1;
  let panX = 0;
  let panY = 0;
  let targetZoom = 1;
  let targetX = 0;
  let targetY = 0;
  let isDragging = false;
  let gesturing = false;
  let moved = false;
  let startX = 0;
  let startY = 0;
  let downX = 0;
  let downY = 0;
  // Pointer capture can retarget the click to the media area, so decide from where the press began.
  let downTarget: HTMLElement | null = null;
  let area: HTMLDivElement;
  let zoomEl: HTMLElement | null = null;
  let frame = 0;
  let lastTime = 0;
  const MIN_ZOOM = 1;
  const MAX_ZOOM = 10;
  const EASE_MS = 75;
  // Clicks on these stay in the viewer; anything else (the dark backdrop) closes it.
  const INSIDE = 'img,video,button,select,input,textarea,label,.info-wrapper,.controls-top,.nav-btn,.toolbar,.strip,.controls,.menu,.more-menu,[role="status"]';

  /** In the Trash: view only; Restore and Delete replace Favorite and Trash. */
  $: trashed = !!photo.trashed_at;
  // A trashed Live Photo's motion half is looked up by folder index, which .data/trash is not; show the still.
  $: isLive = !trashed && (photo.media_subtype === 'live' || photo.media_subtype === 'motion_embedded');
  $: isAnimated = photo.media_subtype === 'animated';
  $: photo.id, resetTransform();
  let failedSrc = '';
  $: sharpSrc = targetZoom > 1.5 && photo.key_time_ms == null && photo.live_effect !== 'long_exposure' && typeof navigator !== 'undefined' && /Mac/.test(navigator.platform) ? convertFileSrc(photo.path) : mediaSrc;
  $: isVideo = photo.media_type === 'video';

  onDestroy(() => cancelAnimationFrame(frame));

  function resetTransform() {
    cancelAnimationFrame(frame);
    frame = 0;
    zoom = targetZoom = 1; panX = targetX = 0; panY = targetY = 0;
  }

  export function reset() {
    resetTransform();
    showInfo = false;
  }

  function step(now: number) {
    const dt = lastTime ? Math.min(now - lastTime, 64) : 16;
    lastTime = now;
    const a = 1 - Math.exp(-dt / EASE_MS);
    zoom += (targetZoom - zoom) * a;
    panX += (targetX - panX) * a;
    panY += (targetY - panY) * a;
    if (Math.abs(targetZoom - zoom) < 0.001 && Math.abs(targetX - panX) < 0.1 && Math.abs(targetY - panY) < 0.1) {
      zoom = targetZoom; panX = targetX; panY = targetY;
      frame = 0;
      return;
    }
    frame = requestAnimationFrame(step);
  }

  function animate() {
    if (reducedMotion) { zoom = targetZoom; panX = targetX; panY = targetY; return; }
    if (!frame) { lastTime = 0; frame = requestAnimationFrame(step); }
  }

  /** Keeps the scaled media covering the area it can; it never slides past its own edges. */
  function clampPan(z: number, x: number, y: number): [number, number] {
    if (z <= MIN_ZOOM || !area) return [0, 0];
    const w = zoomEl?.offsetWidth || area.clientWidth;
    const h = zoomEl?.offsetHeight || area.clientHeight;
    const maxX = Math.max(0, (w * z - area.clientWidth) / 2);
    const maxY = Math.max(0, (h * z - area.clientHeight) / 2);
    return [Math.max(-maxX, Math.min(maxX, x)), Math.max(-maxY, Math.min(maxY, y))];
  }

  /** Zooms so the point under (clientX, clientY) stays put. */
  function zoomAt(next: number, clientX?: number, clientY?: number) {
    if (isVideo || !area) return;
    const z2 = Math.max(MIN_ZOOM, Math.min(MAX_ZOOM, next));
    const rect = area.getBoundingClientRect();
    const px = clientX === undefined ? 0 : clientX - rect.left - rect.width / 2;
    const py = clientY === undefined ? 0 : clientY - rect.top - rect.height / 2;
    const ratio = z2 / targetZoom;
    [targetX, targetY] = clampPan(z2, px - (px - targetX) * ratio, py - (py - targetY) * ratio);
    targetZoom = z2;
    animate();
  }

  function handleWheel(e: WheelEvent) {
    if (isVideo || (gesturing && e.ctrlKey)) return;
    const dy = e.deltaY * (e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? area.clientHeight : 1);
    // Pinch arrives as ctrl+wheel with small deltas; scale it up to feel the same as a gesture.
    zoomAt(targetZoom * Math.exp(-dy * (e.ctrlKey ? 0.01 : 0.002)), e.clientX, e.clientY);
  }

  /** WebKit reports trackpad pinches as gesture events rather than ctrl+wheel. */
  function gestures(node: HTMLElement) {
    let base = 1;
    const start = (e: Event) => { e.preventDefault(); gesturing = true; base = targetZoom; };
    const change = (e: Event) => {
      e.preventDefault();
      const g = e as Event & { scale: number; clientX: number; clientY: number };
      zoomAt(base * g.scale, g.clientX, g.clientY);
    };
    const end = (e: Event) => { e.preventDefault(); gesturing = false; };
    node.addEventListener('gesturestart', start);
    node.addEventListener('gesturechange', change);
    node.addEventListener('gestureend', end);
    return {
      destroy() {
        node.removeEventListener('gesturestart', start);
        node.removeEventListener('gesturechange', change);
        node.removeEventListener('gestureend', end);
      }
    };
  }

  function handleDoubleClick(e: MouseEvent) {
    if (isVideo || (e.target as HTMLElement).closest('button,select,input,.toolbar,.strip,.controls')) return;
    if (targetZoom > 1.01) { targetZoom = 1; targetX = 0; targetY = 0; animate(); }
    else zoomAt(2.5, e.clientX, e.clientY);
  }

  function handlePointerDown(e: PointerEvent) {
    moved = false;
    downX = e.clientX;
    downY = e.clientY;
    if (isVideo || (e.target as HTMLElement).closest('button,select,input')) return;
    isDragging = true;
    startX = e.clientX - targetX;
    startY = e.clientY - targetY;
    area.setPointerCapture(e.pointerId);
  }

  function handlePointerMove(e: PointerEvent) {
    if (Math.hypot(e.clientX - downX, e.clientY - downY) > 5 && e.buttons) moved = true;
    if (!isDragging) return;
    // Panning tracks the pointer 1:1; only zoom changes ease.
    [targetX, targetY] = clampPan(targetZoom, e.clientX - startX, e.clientY - startY);
    panX = targetX;
    panY = targetY;
  }

  function handlePointerUp(e: PointerEvent) {
    isDragging = false;
    if (area.hasPointerCapture(e.pointerId)) area.releasePointerCapture(e.pointerId);
  }

  function handleClick(e: MouseEvent) {
    const wasDrag = moved;
    moved = false;
    if (wasDrag) return;
    const target = downTarget ?? (e.target as HTMLElement);
    downTarget = null;
    // A click anywhere outside the open menu only closes the menu.
    if (menuOpen && !target.closest('.more-menu,.more-btn')) { menuOpen = false; return; }
    if (target.closest(INSIDE)) return;
    onClose();
  }

  function showControlsTemporarily() {
    showControls = true;
    clearTimeout(controlsTimeout);
    controlsTimeout = setTimeout(() => {
      // Never hide under an open menu or while keyboard focus is in the bar.
      if (menuOpen || bar?.contains(document.activeElement)) showControlsTemporarily();
      else showControls = false;
    }, 2500);
  }
  onDestroy(() => clearTimeout(controlsTimeout));

  function trackPointer(e: MouseEvent) {
    showControlsTemporarily();
    if (!stage) return;
    const r = stage.getBoundingClientRect();
    const x = e.clientX - r.left;
    hoverSide = x >= 0 && x < r.width * 0.3 ? 'left' : x <= r.width && x > r.width * 0.7 ? 'right' : null;
  }

  async function openMenu() {
    menuOpen = true;
    await tick();
    menu?.querySelector<HTMLElement>('[role="menuitem"]')?.focus();
  }
  function closeMenu() { menuOpen = false; moreBtn?.focus(); }
  function menuAction(run: () => void) { menuOpen = false; run(); }
  function menuKeys(e: KeyboardEvent) {
    const items = [...menu.querySelectorAll<HTMLElement>('[role="menuitem"]')];
    const i = items.indexOf(document.activeElement as HTMLElement);
    if (e.key === 'ArrowDown') items[(i + 1) % items.length].focus();
    else if (e.key === 'ArrowUp') items[(i - 1 + items.length) % items.length].focus();
    else if (e.key === 'Home') items[0].focus();
    else if (e.key === 'End') items[items.length - 1].focus();
    else if (e.key === 'Escape') closeMenu();
    else if (e.key === 'Tab') menuOpen = false;
    else return;
    if (e.key !== 'Tab') { e.preventDefault(); e.stopPropagation(); }
  }

  async function toggleFavorite() {
    const favorite = photo.favorite ? 0 : 1;
    if (await setFlag([photo.id], 'favorite', !!favorite)) { photo = { ...photo, favorite }; onUpdated(photo); }
  }

  async function trashCurrent() {
    const current = photo;
    if (trashed ? await deletePermanently([current.id]) : await moveToTrash([current.id])) onDelete(current);
  }
  async function restoreCurrent() {
    const current = photo;
    if (await restoreFromTrash([current.id])) onDelete(current);
  }
</script>

<svelte:window
  on:keydown={(e) => {
    if (menuOpen) { if (e.key === 'Escape') closeMenu(); return; }
    if (slideshow || editing || exporting || (e.target as HTMLElement).closest?.('input,select,textarea') || e.metaKey || e.ctrlKey || e.altKey) return;
    if (e.key === 'Escape') { if (showInfo) { showInfo = false; } else { onClose(); } }
    else if (e.key === 'ArrowRight') { e.preventDefault(); onNext(); }
    else if (e.key === 'ArrowLeft') { e.preventDefault(); onPrev(); }
    else if (e.key === 'i' || e.key === 'I') showInfo = !showInfo;
    else if ((e.key === 'f' || e.key === 'F') && !trashed) void toggleFavorite();
    else if (e.key === 'Delete' || e.key === 'Backspace') { e.preventDefault(); void trashCurrent(); }
    else if (e.key === 's' || e.key === 'S') slideshow = true;
    else if ((e.key === 'e' || e.key === 'E') && editable) editing = true;
    else if (e.key === '+' || e.key === '=') { e.preventDefault(); zoomAt(targetZoom * 1.5); }
    else if (e.key === '-') { e.preventDefault(); zoomAt(targetZoom / 1.5); }
    else if (e.key === '0') { e.preventDefault(); zoomAt(1); }
    showControlsTemporarily();
  }}
  on:mousemove={trackPointer}
/>

<!-- svelte-ignore a11y-click-events-have-key-events -->
<!-- svelte-ignore a11y-no-static-element-interactions -->
<div class="lightbox" role="dialog" tabindex="-1" aria-modal="true" aria-label="Photo viewer" transition:fade={{ duration: motion(180) }} on:pointerdown|capture={(e) => (downTarget = e.target as HTMLElement)} on:click={handleClick}>

  <!-- Photo stage: shrinks when the info panel opens. -->
  <div class="stage" bind:this={stage}>
  <!-- svelte-ignore a11y-no-static-element-interactions -->
  <div class="controls-top" class:hidden={!showControls} bind:this={bar} on:focusin={showControlsTemporarily}>
    <button class="ctrl-btn" on:click={onClose} title="Back (Esc)" aria-label="Back">
      <svg viewBox="0 0 24 24" width="22" height="22" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"><line x1="19" y1="12" x2="5" y2="12"/><polyline points="12 19 5 12 12 5"/></svg>
    </button>
    <div class="ctrl-counter">{index + 1} / {total}</div>
    <div class="ctrl-right">
      <button class="ctrl-btn" class:active={showInfo} on:click={() => showInfo = !showInfo} title="Info (I)" aria-label="Info" aria-pressed={showInfo}>
        <svg viewBox="0 0 24 24" width="20" height="20" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"><circle cx="12" cy="12" r="10"/><line x1="12" y1="11" x2="12" y2="16"/><line x1="12" y1="8" x2="12.01" y2="8"/></svg>
      </button>
      {#if !trashed}
      <button class="ctrl-btn" on:click={toggleFavorite} title={photo.favorite ? 'Unfavorite (F)' : 'Favorite (F)'} aria-label="Favorite" aria-pressed={!!photo.favorite}>
        <svg viewBox="0 0 24 24" width="20" height="20" fill={photo.favorite ? 'currentColor' : 'none'} stroke="currentColor" stroke-width="1.5" stroke-linejoin="round"><path d="M12 20s-7-4.4-7-10a4 4 0 0 1 7-2.6A4 4 0 0 1 19 10c0 5.6-7 10-7 10z"/></svg>
      </button>
      {/if}
      {#if editable}
        <button class="ctrl-btn" on:click={() => editing = true} disabled={!mediaSrc} title="Edit (E)" aria-label="Edit">
          <svg viewBox="0 0 24 24" width="20" height="20" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"><line x1="4" y1="7" x2="20" y2="7"/><line x1="4" y1="17" x2="20" y2="17"/><circle cx="9" cy="7" r="2.2" fill="var(--viewer-bg)"/><circle cx="15" cy="17" r="2.2" fill="var(--viewer-bg)"/></svg>
        </button>
      {/if}
      {#if trashed}
      <button class="ctrl-btn text-btn" on:click={restoreCurrent} title="Restore from Trash">Restore</button>
      <button class="ctrl-btn danger" on:click={trashCurrent} title="Delete permanently (⌫)" aria-label="Delete permanently">
        <svg viewBox="0 0 24 24" width="20" height="20" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"><polyline points="3 6 5 6 21 6"/><path d="M19 6l-1 14H6L5 6"/><path d="M10 11v6M14 11v6"/><path d="M9 6V4h6v2"/></svg>
      </button>
      {:else}
      <button class="ctrl-btn danger" on:click={trashCurrent} title="Move to Trash (⌫)" aria-label="Move to Trash">
        <svg viewBox="0 0 24 24" width="20" height="20" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"><polyline points="3 6 5 6 21 6"/><path d="M19 6l-1 14H6L5 6"/><path d="M10 11v6M14 11v6"/><path d="M9 6V4h6v2"/></svg>
      </button>
      {/if}
      <div class="more">
        <button class="ctrl-btn more-btn" bind:this={moreBtn} on:click={() => (menuOpen ? closeMenu() : openMenu())} title="More options" aria-label="More options" aria-haspopup="menu" aria-expanded={menuOpen}>
          <svg viewBox="0 0 24 24" width="20" height="20" fill="currentColor"><circle cx="12" cy="5" r="1.6"/><circle cx="12" cy="12" r="1.6"/><circle cx="12" cy="19" r="1.6"/></svg>
        </button>
        {#if menuOpen}
          <div class="more-menu" role="menu" aria-label="More options" tabindex="-1" bind:this={menu} on:keydown={menuKeys}>
            <button role="menuitem" tabindex="-1" on:click={() => menuAction(() => (slideshow = true))}>Slideshow<kbd>S</kbd></button>
            <button role="menuitem" tabindex="-1" on:click={() => menuAction(() => (exporting = true))}>Export…</button>
            <button role="menuitem" tabindex="-1" on:click={() => menuAction(() => void revealItemInDir(photo.path))}>{revealLabel}</button>
          </div>
        {/if}
      </div>
    </div>
  </div>

  <!-- Prev button -->
  {#if index > 0}
    <button aria-label="Previous photo" class="nav-btn left" class:hidden={!showControls || hoverSide !== 'left'} on:click|stopPropagation={onPrev}>
      <svg viewBox="0 0 24 24" width="24" height="24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"><polyline points="15 18 9 12 15 6"/></svg>
    </button>
  {/if}

  <!-- Media area -->
  <div
    class="media-area"
    bind:this={area}
    use:gestures
    in:scale={{ start: 0.94, duration: motion(220), easing: cubicOut, opacity: 0 }}
    on:wheel|preventDefault={handleWheel}
    on:pointerdown={handlePointerDown}
    on:pointermove={handlePointerMove}
    on:pointerup={handlePointerUp}
    on:pointercancel={handlePointerUp}
    on:dblclick={handleDoubleClick}
    style="touch-action: none;"
  >
    {#if slideshow}
      <!-- Unmounted so videos and viewer key handlers stay quiet under the slideshow. -->
    {:else if !mediaSrc}
      <div class="loading-spinner">
        <div class="spinner"></div>
      </div>
    {:else if isLive || isAnimated}
      <div bind:this={zoomEl} class="zoom-wrap" style="transform: translate({panX}px, {panY}px) scale({zoom});">
        {#key photo.path}
          {#if isLive}<LiveViewer {photo} still={mediaSrc} {onUpdated} />
          {:else}<AnimatedViewer {photo} src={mediaSrc} />{/if}
        {/key}
      </div>
    {:else if isVideo}
      {#key photo.path}<VideoViewer src={mediaSrc} />{/key}
    {:else if photo.projection === 'equirectangular'}
      {#key photo.path}<PanoramaViewer {photo} src={mediaSrc} />{/key}
    {:else if failedSrc === sharpSrc}
      <p class="unreadable" role="status">This file is damaged, or in a format Still can’t show.</p>
    {:else}
      <img
        src={sharpSrc}
        on:error={() => (failedSrc = sharpSrc)}
        alt="Full resolution"
        class="media-img"
        bind:this={zoomEl}
        draggable="false"
        style="transform: translate({panX}px, {panY}px) scale({zoom}); cursor: {isDragging ? 'grabbing' : targetZoom > 1 ? 'grab' : 'default'};"
      />
    {/if}
  </div>

  <!-- Next button -->
  {#if index < total - 1}
    <button aria-label="Next photo" class="nav-btn right" class:hidden={!showControls || hoverSide !== 'right'} on:click|stopPropagation={onNext}>
      <svg viewBox="0 0 24 24" width="24" height="24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"><polyline points="9 18 15 12 9 6"/></svg>
    </button>
  {/if}

  {#if photo.stack_id && !slideshow}
    <!-- Members are viewed in place; the grid keeps showing the cover. -->
    <StackStrip {photo} onPick={(m, src) => { photo = m; mediaSrc = src; }} />
  {/if}
  </div>

  <!-- Info Panel -->
  {#if showInfo}
    <!-- svelte-ignore a11y-no-static-element-interactions -->
    <!-- svelte-ignore a11y-click-events-have-key-events -->
    <div class="info-wrapper" on:click|stopPropagation transition:push>
      <InfoPanel {photo} onClose={() => showInfo = false} onUpdated={(p) => { photo = p; onUpdated(p); }} />
    </div>
  {/if}

</div>

{#if editing}
  <PhotoEditor {photo} src={mediaSrc} onClose={() => (editing = false)} onSaved={() => { editing = false; onEdited(); }} />
{/if}
{#if exporting}
  <ExportDialog photos={[photo]} onClose={() => (exporting = false)} />
{/if}

{#if slideshow}
  <Slideshow {photo} hasNext={index < total - 1} {onNext} {onPrev} onExit={() => slideshow = false} />
{/if}

<style>
  /* The viewer is always near-black, whatever the app theme; its chrome is light-on-dark. */
  .lightbox {
    position: fixed;
    inset: 0;
    background: var(--viewer-bg);
    z-index: 1000;
    display: flex;
    color: rgba(255, 255, 255, 0.92);
    font-family: var(--font);
  }
  .stage {
    position: relative;
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    justify-content: center;
  }

  .controls-top {
    position: absolute;
    top: 0;
    left: 0;
    right: 0;
    height: 64px;
    display: flex;
    align-items: center;
    padding: 0 12px;
    gap: 8px;
    z-index: 10;
    background: linear-gradient(to bottom, rgba(0, 0, 0, 0.6), rgba(0, 0, 0, 0.25) 60%, transparent);
    transition: opacity 0.3s ease;
  }
  .controls-top.hidden, .nav-btn.hidden { opacity: 0; pointer-events: none; }
  .nav-btn.hidden:focus-visible { opacity: 1; pointer-events: auto; }

  .ctrl-btn {
    background: none;
    border: 0;
    color: inherit;
    width: 40px;
    height: 40px;
    border-radius: 50%;
    cursor: pointer;
    display: flex;
    align-items: center;
    justify-content: center;
    transition: background 0.15s;
    flex-shrink: 0;
  }
  .ctrl-btn:hover { background: rgba(255, 255, 255, 0.1); }
  .ctrl-btn:disabled { opacity: 0.4; cursor: default; }
  .ctrl-btn.text-btn { width: auto; padding: 0 14px; border-radius: 20px; font: inherit; font-size: var(--fs-body); font-weight: 500; }
  .ctrl-btn.active { background: rgba(255, 255, 255, 0.16); }
  .ctrl-btn:focus-visible, .nav-btn:focus-visible, .more-menu button:focus-visible { outline: 2px solid rgba(255, 255, 255, 0.8); outline-offset: 2px; }

  .ctrl-counter {
    color: rgba(255, 255, 255, 0.6);
    font-size: var(--fs-meta);
    font-variant-numeric: tabular-nums;
    flex: 1;
  }
  .ctrl-right { display: flex; gap: 4px; align-items: center; }

  .more { position: relative; }
  .more-menu {
    position: absolute;
    top: calc(100% + 6px);
    right: 0;
    min-width: 200px;
    padding: 6px 0;
    background: var(--surface);
    color: var(--text);
    border-radius: 8px;
    box-shadow: 0 4px 16px rgba(0, 0, 0, 0.35);
    display: flex;
    flex-direction: column;
  }
  .more-menu button {
    display: flex;
    justify-content: space-between;
    align-items: center;
    padding: 10px 16px;
    background: none;
    border: 0;
    color: inherit;
    font: inherit;
    font-size: var(--fs-body);
    text-align: left;
    cursor: pointer;
  }
  .more-menu button:hover, .more-menu button:focus { background: var(--surface-hover); outline: none; }
  .more-menu button:focus-visible { outline-offset: -2px; }
  .more-menu kbd { font: inherit; font-size: var(--fs-meta); color: var(--muted); }

  .nav-btn {
    position: absolute;
    top: 50%;
    transform: translateY(-50%);
    background: rgba(0, 0, 0, 0.4);
    border: 0;
    color: #fff;
    width: 48px;
    height: 48px;
    border-radius: 50%;
    cursor: pointer;
    display: flex;
    align-items: center;
    justify-content: center;
    z-index: 10;
    transition: background 0.15s, opacity 0.3s;
  }
  .nav-btn:hover { background: rgba(0, 0, 0, 0.6); }
  .nav-btn.left { left: 16px; }
  .nav-btn.right { right: 16px; }

  .media-area {
    position: relative;
    width: 100%;
    height: 100%;
    display: flex;
    align-items: center;
    justify-content: center;
    overflow: hidden;
  }
  .media-img {
    max-width: 100%;
    max-height: 100%;
    object-fit: contain;
    will-change: transform;
    user-select: none;
  }
  .zoom-wrap { width: 100%; height: 100%; will-change: transform; }

  .unreadable { color: rgba(255, 255, 255, 0.7); font-size: var(--fs-body); padding: 0 24px; text-align: center; }
  .loading-spinner { display: flex; align-items: center; justify-content: center; }
  .spinner {
    width: 28px;
    height: 28px;
    border: 1.5px solid rgba(255, 255, 255, 0.15);
    border-top-color: rgba(255, 255, 255, 0.8);
    border-radius: 50%;
    animation: spin 0.8s linear infinite;
  }
  @keyframes spin { to { transform: rotate(360deg); } }

  /* In the flex row beside the stage, so opening it shrinks the photo instead of covering it. */
  @media (prefers-reduced-motion: reduce) { .controls-top, .nav-btn { transition: none; } }
  .info-wrapper { flex: none; width: 360px; height: 100%; overflow: hidden; display: flex; justify-content: flex-end; }

</style>
