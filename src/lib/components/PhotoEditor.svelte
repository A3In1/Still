<script lang="ts">
  // The one photo editor, iPhone-style: Adjust (light/colour sliders), Filters (presets of those
  // sliders) and Crop (rotate, flip, straighten, aspect). The preview mirrors edit.rs `render`:
  // quarter turns, flip, a straighten that zooms to hide the corners, a crop normalized to that
  // frame, then one colour matrix (the same numbers go to the backend). Saving asks original/copy.
  import { fade } from 'svelte/transition';
  import { editPhotos } from '../actions';
  import type { Photo } from '../types';

  export let photo: Photo;
  export let src: string;
  export let onClose: () => void;
  export let onSaved: () => void;

  type Rect = [number, number, number, number];
  type Adjust = { brightness: number; contrast: number; saturation: number; warmth: number };
  const RATIOS: [string, number | null][] = [['Free', null], ['Square', 1], ['4:3', 4 / 3], ['16:9', 16 / 9]];
  const MIN = 0.05;
  const NONE: Adjust = { brightness: 0, contrast: 0, saturation: 0, warmth: 0 };
  const SLIDERS: [keyof Adjust, string][] = [['brightness', 'Brightness'], ['contrast', 'Contrast'], ['saturation', 'Saturation'], ['warmth', 'Warmth']];
  const FILTERS: [string, Adjust][] = [
    ['Original', NONE],
    ['Vivid', { brightness: 0, contrast: 15, saturation: 35, warmth: 0 }],
    ['Warm', { brightness: 0, contrast: 0, saturation: 10, warmth: 50 }],
    ['Cool', { brightness: 0, contrast: 0, saturation: 0, warmth: -50 }],
    ['Fade', { brightness: 10, contrast: -30, saturation: -20, warmth: 0 }],
    ['Mono', { brightness: 0, contrast: 0, saturation: -100, warmth: 0 }],
    ['Noir', { brightness: -5, contrast: 45, saturation: -100, warmth: 0 }]
  ];

  let tab: 'adjust' | 'filters' | 'crop' = 'adjust';
  let adjust: Adjust = { ...NONE };
  let turns = 0;
  let flip = false;
  let angle = 0;
  let ratio: number | null = null;
  let crop: Rect = [0, 0, 1, 1];
  let natural = { w: 0, h: 0 };
  let box = { w: 0, h: 0 };
  let saving = false;

  // ---- Colour: one 3×4 sRGB matrix (rows r,g,b: [r g b offset]), applied after the geometry ----
  const LUM = [0.2126, 0.7152, 0.0722];
  /** `op ∘ m` for a linear part `l` (3×3) and offset `t`. */
  function then(m: number[], l: number[], t: number[]): number[] {
    const out: number[] = [];
    for (let i = 0; i < 3; i++) {
      for (let j = 0; j < 4; j++) out.push(l[i * 3] * m[j] + l[i * 3 + 1] * m[4 + j] + l[i * 3 + 2] * m[8 + j] + (j === 3 ? t[i] : 0));
    }
    return out;
  }
  const diag = (a: number, b: number, c: number) => [a, 0, 0, 0, b, 0, 0, 0, c];
  function matrix(a: Adjust): number[] {
    const [b, c, s, w] = [a.brightness / 100, a.contrast / 100, 1 + a.saturation / 100, a.warmth / 100];
    const k = 1 + 0.6 * c;
    let m = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0];
    m = then(m, diag(1, 1, 1), [0.25 * b, 0.25 * b, 0.25 * b]);
    m = then(m, diag(k, k, k), [0.5 * (1 - k), 0.5 * (1 - k), 0.5 * (1 - k)]);
    m = then(m, [0, 1, 2].flatMap((i) => LUM.map((l, j) => (1 - s) * l + (i === j ? s : 0))), [0, 0, 0]);
    m = then(m, diag(1 + 0.12 * w, 1, 1 - 0.12 * w), [0, 0, 0]);
    return m;
  }
  /** feColorMatrix wants 4×5 rows with alpha untouched. */
  const svgValues = (m: number[]) => [0, 1, 2].map((i) => `${m[i * 4]} ${m[i * 4 + 1]} ${m[i * 4 + 2]} 0 ${m[i * 4 + 3]}`).join(' ') + ' 0 0 0 1 0';
  const same = (a: Adjust, b: Adjust) => SLIDERS.every(([k]) => a[k] === b[k]);

  $: adjusted = !same(adjust, NONE);

  // ---- Geometry: rotated frame (W×H in image pixels), fitted into the available box ----------
  $: odd = turns % 2 !== 0;
  $: [W, H] = odd ? [natural.h, natural.w] : [natural.w, natural.h];
  $: fit = W && H && box.w && box.h ? Math.min(box.w / W, box.h / H) : 0;
  $: FW = W * fit;
  $: FH = H * fit;
  $: rad = (angle * Math.PI) / 180;
  // Same as straighten_zoom in edit.rs.
  $: zoom = FW && FH ? Math.max((FW * Math.abs(Math.cos(rad)) + FH * Math.abs(Math.sin(rad))) / FW, (FW * Math.abs(Math.sin(rad)) + FH * Math.abs(Math.cos(rad))) / FH) : 1;
  $: cropped = crop.some((v, i) => Math.abs(v - [0, 0, 1, 1][i]) > 1e-3);
  $: changed = turns !== 0 || flip || angle !== 0 || cropped || adjusted;

  /** Largest centered rect of `r` (pixel aspect) inside the frame, or the whole frame. */
  function fullCrop(r: number | null): Rect {
    if (!r || !W || !H) return [0, 0, 1, 1];
    const w = Math.min(1, (r * H) / W);
    const h = Math.min(1, W / (r * H));
    return [(1 - w) / 2, (1 - h) / 2, w, h];
  }
  function setRatio(r: number | null) { ratio = r; crop = fullCrop(r); }
  function rotate(dir: 1 | -1) { turns = (turns + dir + 4) % 4; crop = fullCrop(ratio); }
  function doFlip() { flip = !flip; crop = [1 - crop[0] - crop[2], crop[1], crop[2], crop[3]]; }
  function reset() { turns = 0; flip = false; angle = 0; adjust = { ...NONE }; setRatio(null); }

  // ---- Dragging the crop -----------------------------------------------------------------------
  let drag: { mode: string; x: number; y: number; start: Rect } | null = null;
  function down(e: PointerEvent, mode: string) {
    e.stopPropagation();
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    drag = { mode, x: e.clientX, y: e.clientY, start: [...crop] as Rect };
  }
  function move(e: PointerEvent) {
    if (!drag || !FW) return;
    const dx = (e.clientX - drag.x) / FW;
    const dy = (e.clientY - drag.y) / FH;
    const [x, y, w, h] = drag.start;
    if (drag.mode === 'move') {
      crop = [Math.min(1 - w, Math.max(0, x + dx)), Math.min(1 - h, Math.max(0, y + dy)), w, h];
      return;
    }
    // Corner drag: the opposite corner stays put.
    const left = drag.mode.includes('w');
    const top = drag.mode.includes('n');
    const ax = left ? x + w : x;
    const ay = top ? y + h : y;
    const maxW = left ? ax : 1 - ax;
    const maxH = top ? ay : 1 - ay;
    let nw = Math.min(maxW, Math.max(MIN, left ? w - dx : w + dx));
    let nh = Math.min(maxH, Math.max(MIN, top ? h - dy : h + dy));
    if (ratio) {
      nh = (nw * FW) / (ratio * FH);
      if (nh > maxH) { nh = maxH; nw = (nh * ratio * FH) / FW; }
    }
    crop = [left ? ax - nw : ax, top ? ay - nh : ay, nw, nh];
  }

  async function save() {
    if (!changed || saving) return;
    saving = true;
    const ok = await editPhotos([photo], {
      turns,
      flip: flip || undefined,
      angle: angle || undefined,
      crop: cropped ? crop : undefined,
      color: adjusted ? matrix(adjust) : undefined
    });
    saving = false;
    if (ok) onSaved();
  }

  function key(e: KeyboardEvent) {
    if ((e.target as HTMLElement).closest?.('input')) { if (e.key === 'Escape') (e.target as HTMLElement).blur(); return; }
    if (e.key === 'Escape') { e.stopPropagation(); onClose(); }
    else if (e.key === 'Enter') void save();
  }
</script>

<svelte:window on:keydown={key} />

<svg width="0" height="0" style="position: absolute" aria-hidden="true">
  <filter id="still-edit" color-interpolation-filters="sRGB"><feColorMatrix type="matrix" values={svgValues(matrix(adjust))} /></filter>
  {#each FILTERS as [, a], i}
    <filter id="still-edit-{i}" color-interpolation-filters="sRGB"><feColorMatrix type="matrix" values={svgValues(matrix(a))} /></filter>
  {/each}
</svg>

<div class="editor" role="dialog" aria-modal="true" aria-label="Edit photo" transition:fade={{ duration: 120 }}>
  <div class="stage" bind:clientWidth={box.w} bind:clientHeight={box.h}>
    <!-- svelte-ignore a11y-no-static-element-interactions -->
    <div class="frame" style="width: {FW}px; height: {FH}px" on:pointermove={move} on:pointerup={() => (drag = null)} on:pointercancel={() => (drag = null)}>
      <img
        {src}
        alt=""
        draggable="false"
        on:load={(e) => { const i = e.currentTarget as HTMLImageElement; natural = { w: i.naturalWidth, h: i.naturalHeight }; }}
        style="width: {odd ? FH : FW}px; height: {odd ? FW : FH}px; filter: {adjusted ? 'url(#still-edit)' : 'none'};
          transform: translate(-50%, -50%) rotate({angle}deg) scaleX({flip ? -1 : 1}) rotate({turns * 90}deg) scale({zoom});"
      />
      <!-- svelte-ignore a11y-no-static-element-interactions -->
      <div
        class="crop"
        class:locked={tab !== 'crop'}
        style="left: {crop[0] * 100}%; top: {crop[1] * 100}%; width: {crop[2] * 100}%; height: {crop[3] * 100}%"
        on:pointerdown={(e) => down(e, 'move')}
      >
        {#if tab === 'crop'}
          {#each ['nw', 'ne', 'sw', 'se'] as c}
            <span class="handle {c}" on:pointerdown={(e) => down(e, c)}></span>
          {/each}
        {/if}
      </div>
    </div>
  </div>

  <div class="tools">
    {#if tab === 'adjust'}
      {#each SLIDERS as [k, label]}
        <label class="slider">
          <span>{label}</span>
          <input type="range" min="-100" max="100" step="1" bind:value={adjust[k]} on:dblclick={() => (adjust[k] = 0)} />
          <span class="num">{adjust[k] > 0 ? '+' : ''}{adjust[k]}</span>
        </label>
      {/each}
    {:else if tab === 'filters'}
      {#each FILTERS as [name, a], i}
        <button class="filter" class:active={same(adjust, a)} aria-pressed={same(adjust, a)} on:click={() => (adjust = { ...a })}>
          <img {src} alt="" draggable="false" style="filter: url(#still-edit-{i})" />
          <span>{name}</span>
        </button>
      {/each}
    {:else}
      <button on:click={() => rotate(-1)} title="Rotate left" aria-label="Rotate left">
        <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"><path d="M3 12a9 9 0 1 0 3-6.7"/><polyline points="3 3 3 9 9 9"/></svg>
      </button>
      <button on:click={doFlip} class:active={flip} aria-pressed={flip} title="Flip" aria-label="Flip">
        <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round"><path d="M12 3v18"/><path d="M9 6 3 18h6z"/><path d="M15 6l6 12h-6z"/></svg>
      </button>
      <span class="sep"></span>
      {#each RATIOS as [label, r]}
        <button class:active={ratio === r} aria-pressed={ratio === r} on:click={() => setRatio(r)}>{label}</button>
      {/each}
      <span class="sep"></span>
      <label class="slider">
        <span>Straighten</span>
        <input type="range" min="-45" max="45" step="0.5" bind:value={angle} on:dblclick={() => (angle = 0)} />
        <span class="num">{angle.toFixed(1)}°</span>
      </label>
    {/if}
  </div>

  <div class="bar">
    <button on:click={onClose}>Cancel</button>
    <span class="grow"></span>
    <div class="tabs" role="tablist">
      {#each [['adjust', 'Adjust'], ['filters', 'Filters'], ['crop', 'Crop']] as [id, label]}
        <button role="tab" aria-selected={tab === id} class:active={tab === id} on:click={() => (tab = id as typeof tab)}>{label}</button>
      {/each}
    </div>
    <span class="grow"></span>
    <button on:click={reset} disabled={!changed}>Revert</button>
    <button class="primary" on:click={save} disabled={!changed || saving}>Done</button>
  </div>
</div>

<style>
  .editor { position: fixed; inset: 0; z-index: 1100; background: var(--viewer-bg); color: rgba(255, 255, 255, 0.92); display: flex; flex-direction: column; font-family: var(--font); font-size: var(--fs-body); }
  .stage { flex: 1; min-height: 0; margin: 32px; display: flex; align-items: center; justify-content: center; }
  .frame { position: relative; overflow: hidden; touch-action: none; }
  .frame > img { position: absolute; left: 50%; top: 50%; user-select: none; pointer-events: none; }
  .crop { position: absolute; box-shadow: 0 0 0 9999px rgba(0, 0, 0, 0.55); outline: 1px solid rgba(255, 255, 255, 0.9); cursor: move;
    background-image: linear-gradient(rgba(255,255,255,.25) 1px, transparent 1px), linear-gradient(90deg, rgba(255,255,255,.25) 1px, transparent 1px);
    background-size: 33.333% 33.333%; background-position: -1px -1px; }
  /* Outside the Crop tab, show just the result. */
  .crop.locked { box-shadow: 0 0 0 9999px var(--viewer-bg); outline: 0; background-image: none; pointer-events: none; }
  .handle { position: absolute; width: 16px; height: 16px; background: #fff; border-radius: 2px; }
  .nw { left: -8px; top: -8px; cursor: nwse-resize; }
  .ne { right: -8px; top: -8px; cursor: nesw-resize; }
  .sw { left: -8px; bottom: -8px; cursor: nesw-resize; }
  .se { right: -8px; bottom: -8px; cursor: nwse-resize; }
  .tools { display: flex; align-items: center; justify-content: center; gap: 6px 18px; padding: 8px 16px; min-height: 92px; flex-wrap: wrap; }
  .bar { display: flex; align-items: center; gap: 4px; padding: 10px 16px; border-top: 1px solid rgba(255, 255, 255, 0.1); }
  button { font: inherit; color: inherit; background: none; border: 0; height: 32px; min-width: 32px; padding: 0 10px; border-radius: var(--radius-control); cursor: pointer; display: inline-flex; align-items: center; justify-content: center; }
  button:hover:not(:disabled), button.active { background: rgba(255, 255, 255, 0.14); }
  button:disabled { opacity: 0.4; cursor: default; }
  button:focus-visible { outline: 2px solid rgba(255, 255, 255, 0.8); outline-offset: 1px; }
  .primary { background: #fff; color: #1c1c1a; }
  .primary:hover:not(:disabled) { background: rgba(255, 255, 255, 0.85); }
  .tabs { display: flex; gap: 2px; padding: 2px; border-radius: calc(var(--radius-control) + 2px); background: rgba(255, 255, 255, 0.06); }
  .sep { width: 1px; height: 18px; background: rgba(255, 255, 255, 0.15); margin: 0 6px; }
  .grow { flex: 1; }
  .slider { display: inline-flex; align-items: center; gap: 8px; color: rgba(255, 255, 255, 0.7); }
  .slider input { width: 140px; }
  .num { width: 44px; font-variant-numeric: tabular-nums; }
  .filter { flex-direction: column; height: auto; padding: 4px; gap: 4px; color: rgba(255, 255, 255, 0.7); }
  .filter img { width: 64px; height: 64px; object-fit: cover; border-radius: 4px; }
  .filter.active { color: #fff; }
</style>
