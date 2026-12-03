<script lang="ts">
  // Actions go in the default slot as <button class="action">; see PhotoGrid for the current set.
  export let count: number;
  export let onClear: () => void;
</script>

<div class="selection-bar" role="toolbar" aria-label="Selection actions">
  <button class="clear" on:click={onClear} aria-label="Clear selection" title="Clear selection (Esc)">
    <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"><line x1="18" y1="6" x2="6" y2="18" /><line x1="6" y1="6" x2="18" y2="18" /></svg>
  </button>
  <span class="count">{count.toLocaleString('en-US')} selected</span>
  <span class="divider"></span>
  <slot />
</div>

<style>
  .selection-bar {
    position: absolute;
    left: 50%;
    bottom: 24px;
    transform: translateX(-50%);
    z-index: 5;
    display: flex;
    align-items: center;
    gap: 4px;
    padding: 6px 8px;
    background: var(--surface);
    color: var(--text);
    border: 1px solid var(--hairline);
    border-radius: 10px;
    box-shadow: 0 6px 24px rgba(0, 0, 0, 0.12);
    font-size: var(--fs-body);
    white-space: nowrap;
  }
  .count { padding: 0 10px 0 2px; font-variant-numeric: tabular-nums; font-weight: 500; }
  .divider { width: 1px; height: 18px; background: var(--hairline); margin: 0 4px; }
  .clear, .selection-bar :global(.action) {
    font: inherit;
    color: inherit;
    background: none;
    border: 0;
    cursor: pointer;
    height: 32px;
    padding: 0 12px;
    border-radius: var(--radius-control);
    display: inline-flex;
    align-items: center;
  }
  .clear { width: 32px; padding: 0; justify-content: center; color: var(--muted); }
  .clear:hover, .selection-bar :global(.action:hover) { background: var(--surface-hover); color: var(--text); }
  .selection-bar :global(.action.danger) { color: var(--danger); }
  .selection-bar :global(.action:disabled) { opacity: 0.5; cursor: default; }
  .clear:focus-visible, .selection-bar :global(.action:focus-visible) { outline: 2px solid var(--text); outline-offset: 1px; }
</style>
