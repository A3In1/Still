<script lang="ts">
  import { importState } from './library';

  /** Active photo search, shown in the field. */
  export let query = '';
  /** Sidebar rail state; the ☰ button flips it. */
  export let collapsed = false;
  export let onToggleMenu: () => void;
  export let onOpenSearch: () => void;
  export let onImport: () => void;
  export let onSettings: () => void;

  const isMac = typeof navigator !== 'undefined' && /Mac|iPhone|iPad/.test(navigator.platform);
</script>

<header class="top-bar">
  <div class="brand">
    <button class="icon" on:click={onToggleMenu} aria-label={collapsed ? 'Expand sidebar' : 'Collapse sidebar'} aria-expanded={!collapsed} title="Main menu">
      <svg viewBox="0 0 24 24" width="24" height="24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" aria-hidden="true"><line x1="4" y1="7" x2="20" y2="7" /><line x1="4" y1="12" x2="20" y2="12" /><line x1="4" y1="17" x2="20" y2="17" /></svg>
    </button>
    <span class="logo-mark" aria-hidden="true"></span>
    <span class="wordmark">Still</span>
  </div>

  <button class="search" on:click={onOpenSearch} aria-label="Search your photos" aria-keyshortcuts="Meta+K">
    <svg viewBox="0 0 24 24" width="22" height="22" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" aria-hidden="true"><circle cx="11" cy="11" r="7" /><line x1="20" y1="20" x2="16" y2="16" /></svg>
    <span class="text" class:filled={!!query}>{query || 'Search your photos'}</span>
    <kbd>{isMac ? '⌘' : 'Ctrl'} K</kbd>
  </button>

  <div class="actions">
    <button class="icon" on:click={onImport} disabled={$importState.scanning} aria-label={$importState.scanning ? 'Importing…' : 'Import photos'} title={$importState.scanning ? 'Importing…' : 'Import photos'}>
      {#if $importState.scanning}
        <svg class="spin" viewBox="0 0 24 24" width="22" height="22" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" aria-hidden="true"><path d="M21 12a9 9 0 1 1-3-6.7" /></svg>
      {:else}
        <svg viewBox="0 0 24 24" width="22" height="22" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 16V4" /><polyline points="7 9 12 4 17 9" /><path d="M4 15v4a1 1 0 0 0 1 1h14a1 1 0 0 0 1-1v-4" /></svg>
      {/if}
    </button>
    <button class="icon" on:click={onSettings} aria-label="Settings" title="Settings">
      <svg viewBox="0 0 24 24" width="22" height="22" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="3" /><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06A1.65 1.65 0 0 0 4.68 15a1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06A1.65 1.65 0 0 0 9 4.68a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06A1.65 1.65 0 0 0 19.4 9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z" /></svg>
    </button>
  </div>
</header>

<style>
  .top-bar {
    height: 64px;
    flex-shrink: 0;
    display: flex;
    align-items: center;
    gap: 16px;
    padding: 0 16px 0 12px;
    background: var(--bg);
  }
  /* Same width as the sidebar so the search lines up with the content column. */
  .brand { width: calc(var(--sidebar-width) - 28px); flex-shrink: 0; display: flex; align-items: center; gap: 8px; color: var(--text); }
  /* The logo file is white-on-transparent; used as a mask it follows the theme's text colour. */
  .logo-mark {
    width: 24px; height: 24px; flex-shrink: 0; margin-left: 4px;
    background: currentColor;
    -webkit-mask: url('/logo.png') center / 150% no-repeat;
    mask: url('/logo.png') center / 150% no-repeat;
  }
  .wordmark { font-size: 20px; font-weight: 500; color: var(--muted); }
  .search {
    flex: 1;
    min-width: 0;
    max-width: 720px;
    height: 48px;
    display: flex;
    align-items: center;
    gap: 16px;
    padding: 0 16px;
    background: var(--search-bg);
    border: 0;
    border-radius: 8px;
    transition: background 0.15s, box-shadow 0.15s;
    color: var(--muted);
    font: inherit;
    cursor: text;
    text-align: left;
  }
  .search:hover { background: var(--surface-hover); }
  .search:focus-visible { outline: 2px solid var(--accent); outline-offset: 0; background: var(--surface); box-shadow: var(--shadow-soft); }
  .text { flex: 1; min-width: 0; font-size: 16px; color: var(--muted); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .text.filled { color: var(--text); }
  kbd { font: inherit; font-size: var(--fs-meta); color: var(--muted); }
  .actions { margin-left: auto; display: flex; align-items: center; gap: 4px; }
  .icon {
    display: inline-flex; align-items: center; justify-content: center; width: 40px; height: 40px; flex-shrink: 0;
    background: none; border: 0; color: var(--muted); cursor: pointer; border-radius: 999px;
  }
  .icon:hover:not(:disabled) { background: var(--surface-hover); color: var(--text); }
  .icon:disabled { cursor: default; }
  .icon:focus-visible { outline: 2px solid var(--accent); outline-offset: 0; }
  .spin { animation: spin 1.2s linear infinite; }
  @keyframes spin { to { transform: rotate(360deg); } }
  @media (prefers-reduced-motion: reduce) { .spin { animation: none; } }
</style>
