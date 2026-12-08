<script lang="ts">
  // App bar shown while selecting; it covers the top bar. Visible actions go in the default slot as
  // <button class="action"> (icon + title + aria-label); rarer ones in slot="menu" as <button class="menu-item">.
  export let count: number;
  export let onClear: () => void;
  /** Show the ⋮ overflow menu (the menu slot). */
  export let menu = true;

  let open = false;
  let root: HTMLElement;

  function outside(e: PointerEvent) { if (open && !root.contains(e.target as Node)) open = false; }
  function menuKey(e: KeyboardEvent) {
    // Esc closes only the menu; the grid would otherwise also clear the selection.
    if (e.key === 'Escape') { e.stopPropagation(); open = false; }
  }
</script>

<svelte:window on:pointerdown={outside} />

<div class="selection-bar" role="toolbar" aria-label="Selection actions" bind:this={root}>
  <button class="clear" on:click={onClear} aria-label="Clear selection" title="Clear selection (Esc)">
    <svg viewBox="0 0 24 24" width="22" height="22" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round"><line x1="18" y1="6" x2="6" y2="18" /><line x1="6" y1="6" x2="18" y2="18" /></svg>
  </button>
  <span class="count" aria-live="polite">{count.toLocaleString('en-US')} selected</span>
  <span class="spacer"></span>
  <slot />
  {#if menu}
    <!-- svelte-ignore a11y-no-static-element-interactions -->
    <div class="more" on:keydown={menuKey}>
      <button class="action" aria-label="More options" title="More options" aria-haspopup="menu" aria-expanded={open} on:click={() => (open = !open)}>
        <svg viewBox="0 0 24 24" width="22" height="22" fill="currentColor"><circle cx="12" cy="5" r="1.8" /><circle cx="12" cy="12" r="1.8" /><circle cx="12" cy="19" r="1.8" /></svg>
      </button>
      {#if open}
        <!-- svelte-ignore a11y-click-events-have-key-events -->
        <div class="menu" role="menu" tabindex="-1" on:click={() => (open = false)}><slot name="menu" /></div>
      {/if}
    </div>
  {/if}
</div>

<style>
  .selection-bar {
    position: fixed;
    top: 0;
    left: 0;
    right: 0;
    height: 64px;
    z-index: 50;
    display: flex;
    align-items: center;
    gap: 4px;
    padding: 0 16px 0 12px;
    box-sizing: border-box;
    background: var(--surface);
    color: var(--text);
    border-bottom: 1px solid var(--hairline);
    box-shadow: 0 1px 3px rgba(0, 0, 0, 0.08);
    white-space: nowrap;
    animation: slide-down 0.2s ease-out;
  }
  @keyframes slide-down { from { transform: translateY(-100%); } }
  @media (prefers-reduced-motion: reduce) { .selection-bar { animation: none; } }
  .count { padding-left: 8px; font-size: 18px; font-weight: 400; font-variant-numeric: tabular-nums; }
  .spacer { flex: 1; }
  .clear, .selection-bar :global(.action) {
    color: var(--muted);
    background: none;
    border: 0;
    cursor: pointer;
    width: 40px;
    height: 40px;
    padding: 0;
    border-radius: 50%;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }
  .clear:hover, .selection-bar :global(.action:hover) { background: var(--surface-hover); color: var(--text); }
  .selection-bar :global(.action.danger) { color: var(--danger); }
  .selection-bar :global(.action:disabled) { opacity: 0.5; cursor: default; }
  .clear:focus-visible, .selection-bar :global(.action:focus-visible), .menu :global(.menu-item:focus-visible) { outline: 2px solid var(--accent); outline-offset: -2px; }

  .more { position: relative; }
  .menu {
    position: absolute;
    top: calc(100% + 4px);
    right: 0;
    min-width: 200px;
    padding: 8px 0;
    background: var(--surface);
    border-radius: 8px;
    box-shadow: 0 2px 6px rgba(0, 0, 0, 0.15), 0 8px 24px rgba(0, 0, 0, 0.12);
  }
  .menu :global(.menu-item) {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 24px;
    width: 100%;
    height: 40px;
    padding: 0 16px;
    font: inherit;
    font-size: var(--fs-body);
    color: var(--text);
    background: none;
    border: 0;
    text-align: left;
    cursor: pointer;
  }
  .menu :global(.menu-item:hover) { background: var(--surface-hover); }
  .menu :global(.menu-item:disabled) { opacity: 0.5; cursor: default; }
  .menu :global(kbd) { font: inherit; font-size: var(--fs-label); color: var(--muted); }
</style>
