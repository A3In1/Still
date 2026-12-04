<script lang="ts">
  import { invoke, convertFileSrc } from '@tauri-apps/api/core';
  import { tick } from 'svelte';
  import { formatDuration, formatCount, MONTHS_LONG, dateKey } from '../utils';
  import type { Photo, LayoutItem, TimelineDay, JumpTarget } from '../types';
  import MediaTile from './MediaTile.svelte';
  import SleepyCat from './shell/SleepyCat.svelte';
  import Lightbox from './Lightbox.svelte';
  import SelectionBar from './SelectionBar.svelte';
  import Slideshow from './Slideshow.svelte';
  import ExportDialog from './ExportDialog.svelte';
  import CompareView from './CompareView.svelte';
  import { setFlag, moveToTrash, restoreFromTrash, deletePermanently, editPhotos, canEdit, showToast } from '../actions';
  import DateScrubber from './shell/DateScrubber.svelte';
  import { buildTimeline, type TimelineLayout } from './shell/justify';
  import { gridSize, setGridSize, nearestSize, ROW_HEIGHTS } from '../gridSize';
  import { thumbVersion, cachedThumb, requestThumb, retainOnly, thumbKey, placeholder, forgetThumb } from './shell/thumbs';

  export let photos: Photo[];
  /** Backend day summary (newest first) or null to derive headers from the loaded photos. */
  export let summary: TimelineDay[] | null = null;
  /** Called when the viewer closes (the person page uses it to return to its Faces tab). */
  export let onViewerClose: () => void = () => {};
  export let sortOldest = false;
  export let hasMore = false;
  export let loadMore: (() => Promise<void>) | null = null;
  export let showScrubber = true;
  export let emptyTitle = 'No photos here yet';
  export let emptyText = 'Import a folder to get started.';
  /** Year at the top of the viewport (read-only, for the sidebar). */
  export let activeYear: number | null = null;
  /** Survives unmounting (e.g. switching to Months and back) so the scroll position is kept. */
  export let scrollMemory: { top: number } | null = null;
  /** Which list this grid shows; decides the selection actions and what an action removes from it. */
  export let view: 'timeline' | 'search' | 'favorites' | 'archive' | 'trash' | 'person' | 'blurry' | 'folder' = 'timeline';

  const OVERSCAN = 700;

  let viewport: HTMLElement;
  let canvasWidth = 0;
  let viewportHeight = 600;
  let headerHeight = 0;
  let scrollTop = 0;

  let layout: TimelineLayout = { items: [], height: 0, dayY: new Map(), yearY: new Map() };
  let visibleItems: LayoutItem[] = [];
  const shown = new Set<string>();

  $: summaryMap = summary ? new Map(summary.map((d) => [d.date_key, d])) : null;
  $: yearCounts = summary ? countYears(summary) : null;
  $: displayDays = summary ? (sortOldest ? [...summary].reverse() : summary) : deriveDays(photos);
  // ---- Pinch to resize (like iPhone) -------------------------------------------------------------
  // While pinching, the laid-out grid is only scaled on the GPU around the fingers (smooth, no
  // relayout). On release it snaps to the nearest size, lays out once, and glides from the pinched
  // scale to 1 so the photo under the fingers never jumps.
  let canvasEl: HTMLElement;
  let pinchScale = 1;
  let pinching = false;
  let gliding = false;
  let origin = { x: 0, y: 0 };
  let baseH = 0;
  let pinchAnchor: { frac: number; y: number; scale: number } | null = null;
  $: rowHeight = ROW_HEIGHTS[$gridSize];
  $: layout = buildTimeline(photos, canvasWidth, rowHeight, summaryMap, yearCounts);
  // Runs in the same update as the new layout, so its first frame already shows the pinched scale.
  $: if (pinchAnchor && layout && viewport) {
    const a = pinchAnchor;
    pinchAnchor = null;
    origin = { x: origin.x, y: a.frac * layout.height };
    pinchScale = a.scale;
    void tick().then(() => {
      viewport.scrollTop = canvasEl.offsetTop + a.frac * layout.height - a.y;
      requestAnimationFrame(() => requestAnimationFrame(glide));
    });
  }
  function glide() {
    gliding = true;
    pinchScale = 1;
    setTimeout(() => { if (!pinching) gliding = false; }, 320);
  }
  const scaleRange = () => [(ROW_HEIGHTS[0] * 0.85) / baseH, (ROW_HEIGHTS[ROW_HEIGHTS.length - 1] * 1.15) / baseH];
  function pinchStart(clientX: number, clientY: number) {
    if (!canvasEl || pinching) return;
    const r = canvasEl.getBoundingClientRect();
    origin = { x: clientX - r.left, y: clientY - r.top };
    baseH = rowHeight;
    pinching = true;
    gliding = false;
    pinchScale = 1;
  }
  function pinchMove(scale: number) {
    if (!pinching) return;
    const [lo, hi] = scaleRange();
    pinchScale = Math.max(lo, Math.min(hi, scale));
  }
  function pinchEnd() {
    if (!pinching) return;
    pinching = false;
    const visual = baseH * pinchScale;
    const size = nearestSize(visual);
    const newH = ROW_HEIGHTS[size];
    if (newH === baseH) { glide(); return; }
    // Keep the point under the fingers where it is in the new layout (see the block above).
    pinchAnchor = { frac: origin.y / Math.max(1, layout.height), y: canvasEl.offsetTop + origin.y - viewport.scrollTop, scale: visual / newH };
    setGridSize(size);
  }
  /** Trackpad pinch: WebKit sends gesture events; other engines send ctrl+wheel. */
  function pinch(node: HTMLElement) {
    let gesturing = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const start = (e: Event) => { e.preventDefault(); const g = e as Event & { clientX: number; clientY: number }; gesturing = true; pinchStart(g.clientX, g.clientY); };
    const change = (e: Event) => { e.preventDefault(); pinchMove((e as Event & { scale: number }).scale); };
    const end = (e: Event) => { e.preventDefault(); gesturing = false; pinchEnd(); };
    const wheel = (e: WheelEvent) => {
      if (!e.ctrlKey || gesturing) return;
      e.preventDefault();
      pinchStart(e.clientX, e.clientY);
      pinchMove(pinchScale * Math.exp(-e.deltaY * 0.01));
      clearTimeout(timer);
      timer = setTimeout(pinchEnd, 160);
    };
    node.addEventListener('gesturestart', start);
    node.addEventListener('gesturechange', change);
    node.addEventListener('gestureend', end);
    node.addEventListener('wheel', wheel, { passive: false });
    return {
      destroy() {
        clearTimeout(timer);
        node.removeEventListener('gesturestart', start);
        node.removeEventListener('gesturechange', change);
        node.removeEventListener('gestureend', end);
        node.removeEventListener('wheel', wheel);
      }
    };
  }
  $: updateVisible(layout, scrollTop, viewportHeight, headerHeight, pinchScale);

  function countYears(days: TimelineDay[]) {
    const m = new Map<number, number>();
    for (const d of days) m.set(d.year, (m.get(d.year) || 0) + d.count);
    return m;
  }

  /** Fallback summary built from loaded photos (already in display order). */
  function deriveDays(list: Photo[]): TimelineDay[] {
    const out: TimelineDay[] = [];
    for (const p of list) {
      const key = dateKey(p.mtime);
      const last = out[out.length - 1];
      if (last && last.date_key === key) { last.count++; continue; }
      const [y, m, d] = key.split('-').map(Number);
      out.push({ date_key: key, year: y, month: m, day: d, count: 1, place: null, first_ts: p.mtime });
    }
    return out;
  }

  function updateVisible(l: TimelineLayout, top: number, height: number, headerH: number, scale = 1) {
    const items = l.items;
    if (!items.length) { visibleItems = []; activeYear = null; return; }
    const rel = top - headerH;
    // Pinching out shows more of the grid than the viewport; draw enough to fill it.
    const pad = OVERSCAN + (scale < 1 ? height * (1 / scale - 1) : 0);
    const start = rel - pad;
    const end = rel + height + pad;
    let lo = 0, hi = items.length - 1, startIdx = items.length;
    while (lo <= hi) {
      const m = (lo + hi) >> 1;
      if (items[m].y + items[m].height < start) lo = m + 1;
      else { startIdx = m; hi = m - 1; }
    }
    let endIdx = items.length;
    lo = startIdx; hi = items.length - 1;
    while (lo <= hi) {
      const m = (lo + hi) >> 1;
      if (items[m].y > end) { endIdx = m; hi = m - 1; }
      else lo = m + 1;
    }
    visibleItems = items.slice(startIdx, endIdx);

    // Year shown at the top of the viewport drives the scrubber highlight.
    activeYear = null;
    for (const it of visibleItems) {
      if (it.y + it.height < rel) continue;
      activeYear = it.type === 'year-header' ? it.year : it.type === 'day-header' ? Number(it.dateKey.slice(0, 4)) : new Date(it.photo.mtime * 1000).getFullYear();
      break;
    }

    // Visible tiles first; queued requests for tiles that scrolled away are dropped.
    const keep = new Set<string>();
    for (const it of visibleItems) {
      if (it.type !== 'photo') continue;
      const key = thumbKey(it.photo);
      keep.add(key);
      requestThumb(it.photo);
    }
    retainOnly(keep);

    if (hasMore && loadMore && rel + height > l.height - 2500) void loadMore();
  }

  const srcFor = (p: Photo, _v: number) => cachedThumb(p);

  function handleScroll() {
    scrollTop = viewport.scrollTop;
    if (scrollMemory && restoreTo === null) scrollMemory.top = scrollTop;
  }

  let restoreTo: number | null = scrollMemory?.top || null;
  $: if (restoreTo !== null && viewport && layout.height > 0) {
    const target = restoreTo;
    restoreTo = null;
    void tick().then(() => { if (viewport) { viewport.scrollTop = target; scrollTop = viewport.scrollTop; } });
  }

  /** Scroll to a date, paging in older photos first if the target is not loaded yet. */
  export async function jumpTo(target: JumpTarget) {
    if (!sortOldest && loadMore) {
      let guard = 0;
      while (hasMore && photos.length && photos[photos.length - 1].mtime > target.ts && guard++ < 400) {
        const before = photos.length;
        await loadMore();
        await tick();
        if (photos.length === before) break;
      }
    }
    // A freshly mounted grid needs a frame or two to measure its width and lay out.
    for (let i = 0; i < 20 && !layout.items.length && photos.length; i++) await new Promise((r) => requestAnimationFrame(r));
    await tick();
    restoreTo = null;
    scrollToTarget(target, true);
  }

  /** Scroll only if the target is already laid out (used while dragging the scrubber). */
  function previewTarget(target: JumpTarget) {
    scrollToTarget(target, false);
  }

  function scrollToTarget(target: JumpTarget, smooth: boolean) {
    if (!viewport) return;
    let y: number | undefined;
    if (target.dateKey) y = layout.dayY.get(target.dateKey);
    if (y === undefined && target.month) {
      const prefix = `${target.year}-${String(target.month).padStart(2, '0')}`;
      for (const [key, dy] of layout.dayY) if (key.startsWith(prefix)) { y = dy; break; }
    }
    if (y === undefined && !target.month) y = layout.yearY.get(target.year);
    if (y === undefined) {
      const hit = layout.items.find((it) => it.type === 'photo' && (sortOldest ? it.photo.mtime >= target.ts : it.photo.mtime <= target.ts));
      y = hit?.y;
    }
    if (y === undefined) return;
    const reduce = typeof matchMedia !== 'undefined' && matchMedia('(prefers-reduced-motion: reduce)').matches;
    viewport.scrollTo({ top: headerHeight + y - 8, behavior: smooth && !reduce ? 'smooth' : 'auto' });
  }

  function monthYear(d: TimelineDay | undefined) {
    return d ? `${MONTHS_LONG[d.month - 1]} ${d.year}` : '';
  }

  // ---- Lightbox ---------------------------------------------------------------------------------
  let selectedIndex: number | null = null;
  let lightboxSrc = '';

  // Prefetch must request the viewer's exact edge, otherwise it lands in a different cache entry.
  const displayEdge = () => Math.min(4096, Math.round(Math.max(innerWidth, innerHeight) * devicePixelRatio));
  const warmed = new Set<number>();
  const warm = (neighbor?: Photo) => {
    if (neighbor?.media_type !== 'photo' || neighbor.media_subtype === 'animated' || warmed.has(neighbor.id)) return;
    warmed.add(neighbor.id);
    if (warmed.size > 64) warmed.delete(warmed.values().next().value!);
    // Generate the display file, then let the webview decode it so the next swipe is instant.
    invoke<string>('get_display_image', { path: neighbor.path, edge: displayEdge() })
      .then((file) => { const img = new Image(); img.decoding = 'async'; img.src = convertFileSrc(file); })
      .catch(() => {});
  };
  function prefetchNeighbors(index: number) {
    warm(photos[index + 1]); warm(photos[index - 1]);
    const idle = (window as any).requestIdleCallback ?? ((fn: () => void) => setTimeout(fn, 300));
    idle(() => { if (selectedIndex === index) { warm(photos[index + 2]); warm(photos[index - 2]); } });
  }

  async function openLightbox(index: number) {
    selectedIndex = index;
    lightboxSrc = '';
    const photo = photos[index];
    if (!photo) return;
    // Served by the app's media protocol so the type comes from the extension (e.g. .MOV → QuickTime).
    if (photo.media_type === 'video') { lightboxSrc = convertFileSrc(`video/${photo.id}`, 'gmedia'); prefetchNeighbors(index); return; }
    const cached = cachedThumb(photo);
    if (cached) lightboxSrc = cached;
    if (photo.media_subtype === 'animated') { lightboxSrc = convertFileSrc(photo.path); prefetchNeighbors(index); return; }
    try {
      const file = await invoke<string>('get_display_image', { path: photo.path, edge: displayEdge() });
      if (selectedIndex === index && photos[index]?.id === photo.id) lightboxSrc = convertFileSrc(file);
    } catch {
      if (selectedIndex === index) lightboxSrc = convertFileSrc(photo.path);
    }
    prefetchNeighbors(index);
  }

  function handleDelete(photo: Photo) {
    const idx = photos.findIndex((p) => p.id === photo.id);
    if (idx === -1) return;
    photos = photos.filter((p) => p.id !== photo.id);
    forgetThumb(photo);
    if (selectedIndex !== null && selectedIndex >= photos.length) selectedIndex = photos.length > 0 ? photos.length - 1 : null;
    if (selectedIndex !== null) openLightbox(selectedIndex);
  }

  function handleUpdated(updated: Photo) {
    const idx = photos.findIndex((p) => p.id === updated.id);
    if (idx !== -1) { photos[idx] = updated; photos = [...photos]; }
  }

  function handlePrev() { if (selectedIndex !== null && selectedIndex > 0) openLightbox(selectedIndex - 1); }
  async function handleNext() {
    if (selectedIndex === null) return;
    if (selectedIndex >= photos.length - 2 && hasMore && loadMore) { await loadMore(); await tick(); }
    if (selectedIndex < photos.length - 1) openLightbox(selectedIndex + 1);
  }
  function handleClose() { selectedIndex = null; lightboxSrc = ''; onViewerClose(); }
  /** Opens the viewer on this photo; false when it is not in this grid. */
  export function openPhoto(id: number): boolean {
    const i = photos.findIndex((p) => p.id === id);
    if (i >= 0) void openLightbox(i);
    return i >= 0;
  }
  function handleEdited() { if (selectedIndex !== null && photos[selectedIndex]) { forgetThumb(photos[selectedIndex]); openLightbox(selectedIndex); } }

  // ---- Export / rotate / slideshow over the selection ----------------------------------------------
  let exportList: Photo[] | null = null;
  let comparing: Photo[] | null = null;
  $: canCompare = chosen.length >= 2 && chosen.length <= 4 && chosen.every((p) => p.media_type !== 'video');
  let show: Photo[] | null = null;
  let slideAt = 0;
  async function rotateSelection(turns: 1 | -1) {
    const editable = chosen.filter(canEdit);
    if (!editable.length) { showToast({ text: 'Videos, Live Photos, animations and 360° photos can’t be rotated' }); return; }
    if (busy) return;
    busy = true;
    try { await editPhotos(editable, { turns }); } finally { busy = false; }
  }

  // ---- Selection ----------------------------------------------------------------------------------
  let selected = new Set<number>();
  let anchor: number | null = null;
  let busy = false;
  $: chosen = selected.size ? photos.filter((p) => selected.has(p.id)) : [];
  $: allFavorite = chosen.length > 0 && chosen.every((p) => p.favorite);
  $: allArchived = chosen.length > 0 && chosen.every((p) => p.archived);
  // Photos that left the list (reload, another action) must not stay selected unseen.
  $: prune(photos);
  function prune(list: Photo[]) {
    if (!selected.size) return;
    const ids = new Set(list.map((p) => p.id));
    if ([...selected].some((id) => !ids.has(id))) selected = new Set([...selected].filter((id) => ids.has(id)));
  }

  function clearSelection() { selected = new Set(); anchor = null; }

  function select(index: number, e: MouseEvent) {
    const id = photos[index].id;
    if (e.shiftKey && anchor !== null && photos[anchor]) {
      const [a, b] = anchor < index ? [anchor, index] : [index, anchor];
      for (let i = a; i <= b; i++) selected.add(photos[i].id);
    } else if (selected.has(id)) selected.delete(id);
    else selected.add(id);
    anchor = index;
    selected = selected;
  }

  function tileClick(e: MouseEvent, index: number) {
    if (selected.size || e.shiftKey || e.metaKey || e.ctrlKey) select(index, e);
    else openLightbox(index);
  }

  const dayPhotos = (key: string) => photos.filter((p) => dateKey(p.mtime) === key);
  const daySelected = (key: string, sel: Set<number>) => sel.size > 0 && dayPhotos(key).every((p) => sel.has(p.id));
  function selectDay(key: string) {
    const all = daySelected(key, selected);
    for (const p of dayPhotos(key)) { if (all) selected.delete(p.id); else selected.add(p.id); }
    selected = selected;
  }

  const belongs = (p: Photo) => (view === 'favorites' ? !!p.favorite : view === 'archive' ? !!p.archived : view === 'timeline' ? !p.archived : true);
  /** Applies `patch` to these photos, or drops them; photos that no longer fit this view drop out. */
  function update(ids: Set<number>, patch?: Partial<Photo>) {
    photos = photos.flatMap((p) => {
      if (!ids.has(p.id)) return [p];
      const next = patch ? { ...p, ...patch } : null;
      return next && belongs(next) ? [next] : [];
    });
  }

  async function looksFine(ids: number[]): Promise<boolean> {
    try { await invoke('dismiss_quality', { ids }); return true; }
    catch (e) { showToast({ text: String(e) }); return false; }
  }

  /** Runs a bulk action on the selection. To add one, add a button below calling act(). */
  async function act(task: (ids: number[]) => Promise<boolean>, patch?: Partial<Photo>) {
    const ids = chosen.map((p) => p.id);
    if (!ids.length || busy) return;
    busy = true;
    try {
      if (await task(ids)) { update(new Set(ids), patch); clearSelection(); }
    } finally {
      busy = false;
    }
  }

  async function toggleFavorite(p: Photo) {
    const favorite = p.favorite ? 0 : 1;
    if (await setFlag([p.id], 'favorite', !!favorite)) update(new Set([p.id]), { favorite });
  }

  const daysLeft = (p: Photo) => Math.max(0, 30 - Math.floor((Date.now() / 1000 - (p.trashed_at ?? 0)) / 86400));

  function onKeydown(e: KeyboardEvent) {
    if (selectedIndex !== null || show || exportList || (e.target as HTMLElement | null)?.closest?.('input, textarea, select, [contenteditable="true"]')) return;
    if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'a') { e.preventDefault(); selected = new Set(photos.map((p) => p.id)); }
    else if (e.key === 'Escape' && selected.size) clearSelection();
    else if ((e.key === 'Delete' || e.key === 'Backspace') && selected.size && view !== 'trash') { e.preventDefault(); void act(moveToTrash); }
    else if ((e.key === 'r' || e.key === 'R') && !e.metaKey && !e.ctrlKey && selected.size && view !== 'trash') void rotateSelection(e.shiftKey ? -1 : 1);
  }
</script>

<svelte:window on:keydown={onKeydown} />

<div class="grid-wrap">
  <div class="grid-viewport" class:with-scrubber={showScrubber} bind:this={viewport} use:pinch bind:clientHeight={viewportHeight} on:scroll={handleScroll}>
    <div class="header-slot" bind:clientHeight={headerHeight}><slot name="header" /></div>

    {#if photos.length === 0}
      <slot name="empty">
        <div class="empty-state">
          <SleepyCat size={132} />
          <p>{emptyTitle}</p>
          <span>{emptyText}</span>
        </div>
      </slot>
    {:else}
      <div class="scroll-canvas" class:pinching class:gliding bind:this={canvasEl} style="height: {layout.height}px; transform: scale({pinchScale}); transform-origin: {origin.x}px {origin.y}px" bind:clientWidth={canvasWidth}>
        {#each visibleItems as item (item.id)}
          {#if item.type === 'year-header'}
            <div class="year-header" style="top: {item.y}px; height: {item.height}px">
              <h2>{item.year}</h2>
              {#if item.count}<span class="year-count">{formatCount(item.count, 'photo')}</span>{/if}
              <span class="rule"></span>
            </div>
          {:else if item.type === 'day-header'}
            {@const dayOn = daySelected(item.dateKey, selected)}
            <div class="day-header" class:compact={item.compact} class:selecting={selected.size > 0}
              style="top: {item.y}px; height: {item.height}px; left: {item.x ?? 0}px; {item.width ? `width: ${item.width}px; right: auto;` : ''}">
              <h3>{item.title}</h3>
              {#if item.place}<span class="place">{item.place}</span>{/if}
              {#if !item.compact}<span class="day-count">{formatCount(item.count, 'photo')}</span>{/if}
              <button class="day-check" class:on={dayOn} role="checkbox" aria-checked={dayOn} aria-label="Select {item.title}" on:click={() => selectDay(item.dateKey)}>
                <svg viewBox="0 0 24 24" width="12" height="12" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"><polyline points="5 12.5 10 17 19 7.5" /></svg>
              </button>
            </div>
          {:else}
            {@const src = srcFor(item.photo, $thumbVersion)}
            {@const key = thumbKey(item.photo)}
            {@const isSelected = selected.has(item.photo.id)}
            <div class="cell" class:selecting={selected.size > 0} class:selected={isSelected} style="top: {item.y}px; left: {item.x}px; width: {item.width}px; height: {item.height}px">
            <button
              class="tile"
              aria-label={selected.size ? 'Select photo' : 'Open photo'}
              on:click={(e) => tileClick(e, item.index)}
            >
              {#if item.photo.thumbhash && !shown.has(key)}<img src={placeholder(item.photo.thumbhash)} class="tile-img" alt="" draggable="false" />{/if}
              {#if src}
                <img
                  {src}
                  class="tile-img real"
                  class:in={shown.has(key)}
                  alt=""
                  draggable="false"
                  on:load={(e) => { e.currentTarget.classList.add('in'); shown.add(key); }}
                />
                <!-- Hover playback reads the folder index by the file's own directory, which .data/trash is not. -->
                {#if view !== 'trash' && ['animated', 'live', 'motion_embedded'].includes(item.photo.media_subtype || '')}<MediaTile photo={item.photo} />{/if}
                {#if view === 'trash' && item.photo.trashed_at}<span class="days-left">{formatCount(daysLeft(item.photo), 'day')} left</span>{/if}
                {#if item.photo.media_type === 'video'}
                  <span class="video-badge">
                    <svg viewBox="0 0 24 24" width="12" height="12" fill="currentColor"><polygon points="7 4 19 12 7 20 7 4" /></svg>
                    {#if item.photo.duration}{formatDuration(item.photo.duration)}{/if}
                  </span>
                {/if}
                {#if item.photo.projection === 'equirectangular'}<span class="video-badge">360°</span>{/if}
                {#if view !== 'trash' && (item.photo.stack_raw || (item.photo.stack_count ?? 0) > 1)}
                  <span class="days-left" title="Stack: open to see every frame">{[item.photo.stack_raw && 'RAW', (item.photo.stack_count ?? 0) > 1 && `${item.photo.stack_count} frames`].filter(Boolean).join(' · ')}</span>
                {/if}
              {/if}
            </button>
            <button class="check" role="checkbox" aria-checked={isSelected} aria-label="Select photo" on:click={(e) => select(item.index, e)}>
              <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"><polyline points="5 12.5 10 17 19 7.5" /></svg>
            </button>
            {#if view !== 'trash'}
              <button class="heart" class:on={!!item.photo.favorite} aria-pressed={!!item.photo.favorite} aria-label={item.photo.favorite ? 'Unfavorite' : 'Favorite'} on:click={() => toggleFavorite(item.photo)}>
                <svg viewBox="0 0 24 24" width="18" height="18" fill={item.photo.favorite ? 'currentColor' : 'none'} stroke="currentColor" stroke-width="1.75" stroke-linejoin="round"><path d="M12 20s-7-4.4-7-10a4 4 0 0 1 7-2.6A4 4 0 0 1 19 10c0 5.6-7 10-7 10z" /></svg>
              </button>
            {/if}
            </div>
          {/if}
        {/each}
      </div>
      <footer class="grid-footer">
        <span>{#if displayDays.length}{monthYear(displayDays[0])}{#if displayDays.length > 1} — {monthYear(displayDays[displayDays.length - 1])}{/if}{/if}</span>
        <span>{hasMore ? 'Scroll to explore your library ↓' : ''}</span>
      </footer>
    {/if}
  </div>

  {#if showScrubber && photos.length > 0 && displayDays.length > 0}
    <div class="scrubber-slot" style="top: {Math.max(16, headerHeight - scrollTop + 8)}px">
      <DateScrubber days={displayDays} {activeYear} onJump={jumpTo} onPreview={previewTarget} />
    </div>
  {/if}

  {#if selected.size}
    <SelectionBar count={selected.size} onClear={clearSelection}>
      <!-- Selection actions: add a <button class="action"> calling act(task, patch?). -->
      {#if view === 'trash'}
        <button class="action" disabled={busy} on:click={() => act(restoreFromTrash)}>Restore</button>
        <button class="action danger" disabled={busy} on:click={() => act(deletePermanently)}>Delete permanently</button>
      {:else}
        {#if view === 'blurry'}
          <button class="action" disabled={busy} on:click={() => act(looksFine)} title="Remove from this list for good">Looks fine</button>
        {/if}
        <button class="action" disabled={busy} on:click={() => act((ids) => setFlag(ids, 'favorite', !allFavorite), { favorite: allFavorite ? 0 : 1 })}>{allFavorite ? 'Unfavorite' : 'Favorite'}</button>
        <button class="action" disabled={busy} on:click={() => act((ids) => setFlag(ids, 'archived', !allArchived), { archived: allArchived ? 0 : 1 })}>{allArchived ? 'Unarchive' : 'Archive'}</button>
        <button class="action" disabled={busy} on:click={() => (exportList = chosen)}>Export</button>
        {#if canCompare}<button class="action" disabled={busy} on:click={() => (comparing = chosen)} title="Show these photos side by side">Compare</button>{/if}
        <button class="action" disabled={busy} on:click={(e) => rotateSelection(e.shiftKey ? -1 : 1)} title="Rotate right (R) · ⇧ rotates left">Rotate</button>
        <button class="action" disabled={busy} on:click={() => { show = chosen; slideAt = 0; }}>Slideshow</button>
        <button class="action danger" disabled={busy} on:click={() => act(moveToTrash)}>Move to Trash</button>
      {/if}
    </SelectionBar>
  {/if}
</div>

{#if selectedIndex !== null && photos[selectedIndex]}
  <Lightbox
    photo={photos[selectedIndex]}
    index={selectedIndex}
    total={photos.length}
    mediaSrc={lightboxSrc}
    onClose={handleClose}
    onPrev={handlePrev}
    onNext={handleNext}
    onDelete={handleDelete}
    onUpdated={handleUpdated}
    onEdited={handleEdited}
  />
{/if}

{#if show?.[slideAt]}
  <Slideshow photo={show[slideAt]} next={show[slideAt + 1]} hasNext={slideAt < show.length - 1}
    onNext={() => (slideAt = Math.min(slideAt + 1, (show?.length ?? 1) - 1))} onPrev={() => (slideAt = Math.max(0, slideAt - 1))} onExit={() => (show = null)} />
{/if}
{#if exportList}
  <ExportDialog photos={exportList} onClose={() => (exportList = null)} />
{/if}
{#if comparing}
  <CompareView photos={comparing} onClose={() => (comparing = null)} onTrashed={(ids) => { update(new Set(ids)); for (const id of ids) selected.delete(id); selected = selected; }} />
{/if}

<style>
  .grid-wrap { position: relative; flex: 1; min-width: 0; min-height: 0; display: flex; }
  .grid-viewport {
    flex: 1;
    overflow-y: auto;
    /* Keep the width stable when the scrollbar appears, so the justified layout doesn't re-flow in a loop. */
    scrollbar-gutter: stable;
    position: relative;
    height: 100%;
    padding: 0 var(--gutter) var(--gutter);
    box-sizing: border-box;
    background: var(--bg);
  }
  .grid-viewport.with-scrubber { padding-right: calc(var(--gutter) + 72px); }
  .grid-viewport::-webkit-scrollbar { width: 0; height: 0; }
  .grid-viewport.with-scrubber .header-slot { margin-right: -72px; }

  .scroll-canvas { position: relative; width: 100%; }
  .scroll-canvas.pinching { will-change: transform; }
  .scroll-canvas.gliding { transition: transform 0.3s cubic-bezier(0.2, 0.8, 0.2, 1); }
  @media (prefers-reduced-motion: reduce) { .scroll-canvas.gliding { transition: none; } }

  .year-header, .day-header, .cell { position: absolute; left: 0; }
  .year-header {
    right: 0;
    display: flex;
    align-items: center;
    gap: 14px;
    user-select: none;
  }
  .year-header h2 { margin: 0; font-size: var(--fs-year); font-weight: 700; letter-spacing: -0.02em; color: var(--text); font-variant-numeric: tabular-nums; }
  .year-count { font-size: var(--fs-meta); font-weight: 600; color: var(--accent); background: var(--accent-soft); padding: 3px 10px; border-radius: 999px; }
  .rule { flex: 1; height: 1px; background: var(--hairline); opacity: 0.6; }

  .day-header {
    right: 0;
    display: flex;
    align-items: center;
    gap: 10px;
    padding-bottom: 2px;
    box-sizing: border-box;
    user-select: none;
    min-width: 0;
  }
  .day-header.compact .day-check { margin-left: auto; }
  .day-header.compact h3 { overflow: hidden; text-overflow: ellipsis; flex-shrink: 1; min-width: 0; }
  .day-header h3 { margin: 0; font-size: var(--fs-day); font-weight: 700; color: var(--text); white-space: nowrap; }
  .place { font-size: var(--fs-meta); color: var(--muted); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; min-width: 0; }
  .day-count { margin-left: auto; font-size: var(--fs-meta); color: var(--muted); white-space: nowrap; }

  .tile {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    padding: 0;
    border: 0;
    margin: 0;
    cursor: pointer;
    overflow: hidden;
    background: var(--placeholder);
    border-radius: var(--radius-photo);
    display: block;
  }
  .tile:focus-visible { outline: 2px solid var(--text); outline-offset: 2px; }
  .tile-img {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
  }
  .tile-img.real { opacity: 0; transition: opacity 120ms ease-out, filter 0.15s; }
  .tile-img.real.in { opacity: 1; }
  .tile:hover .tile-img.real { filter: brightness(1.03) saturate(1.05); }
  @media (prefers-reduced-motion: reduce) { .tile-img.real { transition: none; } }

  .cell .tile { transition: transform 0.2s ease-out, box-shadow 0.2s; }
  .cell.selected .tile { transform: scale(0.9); box-shadow: 0 0 0 3px var(--accent); }
  .check, .heart, .day-check {
    padding: 0;
    border: 0;
    cursor: pointer;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }
  .check, .heart {
    position: absolute;
    top: 8px;
    color: #fff;
    background: none;
    opacity: 0;
    transition: opacity 0.12s, transform 0.12s;
    filter: drop-shadow(0 0 3px rgba(0, 0, 0, 0.5));
  }
  .check { left: 8px; width: 22px; height: 22px; border-radius: 50%; border: 1.5px solid #fff; }
  .check svg { opacity: 0; }
  .heart { right: 8px; width: 28px; height: 28px; }
  .heart.on { color: var(--heart); animation: pop 0.38s var(--spring); }
  .check:active, .heart:active { transform: scale(0.85); }
  .cell:hover .check, .cell:hover .heart, .cell.selecting .check, .heart.on, .check:focus-visible, .heart:focus-visible { opacity: 1; }
  .cell.selected .check { background: var(--accent); color: var(--on-accent); border-color: #fff; animation: pop 0.32s var(--spring); }
  .cell.selected .check svg { opacity: 1; }
  .check:focus-visible, .heart:focus-visible { outline: 2px solid #fff; outline-offset: 1px; }
  .day-check {
    width: 20px; height: 20px; flex-shrink: 0;
    border-radius: 50%;
    border: 1.5px solid var(--muted);
    background: none;
    color: var(--bg);
    opacity: 0;
    transition: opacity 0.12s;
  }
  .day-check svg { opacity: 0; }
  .day-header:hover .day-check, .day-header.selecting .day-check, .day-check:focus-visible { opacity: 1; }
  .day-check.on { background: var(--accent); border-color: var(--accent); color: var(--on-accent); animation: pop 0.32s var(--spring); }
  .day-check.on svg { opacity: 1; }
  .day-check:focus-visible { outline: 2px solid var(--text); outline-offset: 2px; }
  @media (prefers-reduced-motion: reduce) { .cell .tile, .check, .heart, .day-check { transition: none; } }

  .days-left {
    position: absolute;
    left: 8px;
    bottom: 8px;
    color: #fff;
    font-size: var(--fs-label);
    font-weight: 600;
    text-shadow: 0 0 6px rgba(0, 0, 0, 0.6);
    pointer-events: none;
  }

  .video-badge {
    position: absolute;
    right: 8px;
    bottom: 8px;
    display: inline-flex;
    align-items: center;
    gap: 4px;
    color: #fff;
    font-size: var(--fs-label);
    font-weight: 600;
    font-variant-numeric: tabular-nums;
    text-shadow: 0 0 6px rgba(0, 0, 0, 0.6);
    pointer-events: none;
  }

  .grid-footer {
    display: flex;
    justify-content: space-between;
    padding: 28px 0 8px;
    font-size: var(--fs-meta);
    color: var(--muted);
  }

  .scrubber-slot { position: absolute; right: 16px; bottom: 16px; width: 72px; }

  .empty-state {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    min-height: 50vh;
    gap: 6px;
    text-align: center;
  }
  .empty-state :global(.cat) { margin-bottom: 10px; }
  .empty-state p { margin: 0; font-family: var(--font-round); font-size: 17px; font-weight: 600; color: var(--text); }
  .empty-state span { font-size: var(--fs-meta); color: var(--muted); }
</style>
