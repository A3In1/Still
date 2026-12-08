<script lang="ts">
  import type { JumpTarget, TimelineDay } from '../../types';
  import { MONTHS_SHORT } from '../../utils';

  /** Days in display order (newest first, or oldest first when sorted that way). */
  export let days: TimelineDay[];
  export let activeYear: number | null = null;
  export let onJump: (target: JumpTarget) => void;
  /** Called while dragging; should only scroll if the target is already loaded. */
  export let onPreview: (target: JumpTarget) => void = () => {};

  type Tick = { kind: 'year' | 'month'; label: string; full: string; target: JumpTarget };

  let height = 400;
  let dragging = false;
  let hoverIndex: number | null = null;
  /** Pointer position inside the list, for the hover line and bubble. */
  let pointerY = 0;
  let listEl: HTMLElement;

  $: years = groupYears(days);
  $: ticks = buildTicks(years, activeYear);
  $: spacing = ticks.length ? Math.max(14, Math.min(38, (height - 16) / ticks.length)) : 38;

  function groupYears(list: TimelineDay[]) {
    const out: { year: number; months: { month: number; ts: number }[]; ts: number }[] = [];
    for (const d of list) {
      let y = out[out.length - 1];
      if (!y || y.year !== d.year) { y = { year: d.year, months: [], ts: d.first_ts }; out.push(y); }
      const m = y.months[y.months.length - 1];
      if (!m || m.month !== d.month) y.months.push({ month: d.month, ts: d.first_ts });
    }
    return out;
  }

  function buildTicks(list: typeof years, active: number | null): Tick[] {
    const out: Tick[] = [];
    for (const y of list) {
      out.push({ kind: 'year', label: String(y.year), full: `${MONTHS_SHORT[y.months[0].month - 1]} ${y.year}`, target: { ts: y.ts, year: y.year } });
      if (y.year === active && y.months.length > 1) {
        // Skip the first month: the year tick already points there.
        const months = y.months.slice(1);
        const step = Math.ceil(months.length / 6);
        months.forEach((m, i) => {
          if (i % step) return;
          out.push({ kind: 'month', label: MONTHS_SHORT[m.month - 1], full: `${MONTHS_SHORT[m.month - 1]} ${y.year}`, target: { ts: m.ts, year: y.year, month: m.month } });
        });
      }
    }
    return out;
  }

  function indexAt(clientY: number): number | null {
    if (!listEl || !ticks.length) return null;
    const top = listEl.getBoundingClientRect().top;
    pointerY = Math.max(0, Math.min(ticks.length * spacing, clientY - top));
    return Math.max(0, Math.min(ticks.length - 1, Math.floor((clientY - top) / spacing)));
  }

  function down(e: PointerEvent) {
    dragging = true;
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    hoverIndex = indexAt(e.clientY);
  }
  function move(e: PointerEvent) {
    const i = indexAt(e.clientY);
    if (i !== hoverIndex && dragging && i !== null) onPreview(ticks[i].target);
    hoverIndex = i;
  }
  function up(e: PointerEvent) {
    if (!dragging) return;
    dragging = false;
    const i = indexAt(e.clientY);
    if (i !== null) onJump(ticks[i].target);
  }
  function key(e: KeyboardEvent, i: number) {
    if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); onJump(ticks[i].target); }
  }
</script>

<div class="scrubber" bind:clientHeight={height}>
  {#if ticks.length}
    <div
      class="list"
      role="slider"
      tabindex="-1"
      aria-label="Jump to date"
      aria-valuemin={0}
      aria-valuemax={ticks.length - 1}
      aria-valuenow={hoverIndex ?? 0}
      bind:this={listEl}
      on:pointerdown={down}
      on:pointermove={move}
      on:pointerup={up}
      on:pointercancel={() => (dragging = false)}
      on:pointerleave={() => { if (!dragging) hoverIndex = null; }}
    >
      {#each ticks as tick, i (tick.kind + tick.full)}
        <div
          class="tick {tick.kind}"
          class:active={tick.kind === 'year' && Number(tick.label) === activeYear}
          class:hover={hoverIndex === i}
          style="height:{spacing}px"
          role="button"
          tabindex="0"
          on:keydown={(e) => key(e, i)}
        >
          <span class="dash"></span><span class="label">{tick.label}</span>
        </div>
      {/each}
    </div>
    {#if hoverIndex !== null && ticks[hoverIndex]}
      <div class="indicator" style="top:{pointerY}px"></div>
      <div class="bubble" style="top:{pointerY}px">{ticks[hoverIndex].full}</div>
    {/if}
  {/if}
</div>

<style>
  .scrubber { position: relative; height: 100%; width: 72px; user-select: none; }
  .list { position: relative; cursor: pointer; touch-action: none; padding-top: 0; }
  /* Thin track along the right edge. */
  .list::after { content: ''; position: absolute; top: 0; bottom: 0; right: 0; width: 1px; background: var(--hairline); }
  .tick { display: flex; flex-direction: row-reverse; align-items: center; gap: 6px; color: var(--muted); font-size: var(--fs-label); font-variant-numeric: tabular-nums; outline: none; }
  .tick.month { font-size: 11px; opacity: 0.8; }
  .dash { width: 4px; height: 1px; background: var(--hairline); flex-shrink: 0; }
  .tick.active { color: var(--text); font-weight: 500; }
  .tick.hover, .tick:focus-visible { color: var(--text); }
  .tick:focus-visible .label { outline: 2px solid var(--accent); outline-offset: 2px; border-radius: 2px; }
  .indicator { position: absolute; right: 0; width: 24px; height: 2px; margin-top: -1px; background: var(--accent); pointer-events: none; }
  .bubble {
    position: absolute; right: 32px; transform: translateY(-50%);
    background: var(--surface); color: var(--text); font-size: var(--fs-meta); font-weight: 500;
    padding: 6px 12px; border-radius: 999px; white-space: nowrap; pointer-events: none;
    box-shadow: 0 1px 3px rgba(0, 0, 0, 0.2), 0 4px 12px rgba(0, 0, 0, 0.1);
  }
</style>
