<script lang="ts">
  import { timelineSummary, indexStatus, faceStatus, libraryStats, importState } from './shell/library';
  import { formatBytes } from '../utils';

  export let viewMode: 'photos' | 'people' | 'settings' | 'favorites' | 'archive' | 'trash' | 'duplicates' | 'folders' = 'photos';
  export let activeYear: number | null = null;
  export let onYear: (year: number) => void = () => {};
  export let onAllYears: () => void = () => {};

  /** Icon-only rail; toggled (and remembered) by the ☰ button in the TopBar. */
  export let collapsed = false;

  const nav: { id: 'photos' | 'people' | 'folders' | 'favorites' | 'archive' | 'duplicates' | 'trash'; label: string; icon: string }[] = [
    { id: 'photos', label: 'Photos', icon: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><rect x="7" y="3" width="14" height="14" rx="1.5"/><path d="M17 21H4.5A1.5 1.5 0 0 1 3 19.5V7"/><circle cx="12" cy="8" r="1.5"/><path d="m21 13-3.5-3.5L11 16"/></svg>` },
    { id: 'people', label: 'People', icon: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><circle cx="9" cy="8" r="3.5"/><path d="M2.5 20a6.5 6.5 0 0 1 13 0"/><path d="M15.5 4.6a3.5 3.5 0 0 1 0 6.8"/><path d="M18 14.2a6.5 6.5 0 0 1 3.5 5.8"/></svg>` },
    { id: 'folders', label: 'Folders', icon: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round"><path d="M3 6.5A1.5 1.5 0 0 1 4.5 5h4.6l2 2.2h8.4A1.5 1.5 0 0 1 21 8.7v9.8a1.5 1.5 0 0 1-1.5 1.5h-15A1.5 1.5 0 0 1 3 18.5z"/></svg>` },
    { id: 'favorites', label: 'Favorites', icon: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round"><path d="M12 20s-7-4.4-7-10a4 4 0 0 1 7-2.6A4 4 0 0 1 19 10c0 5.6-7 10-7 10z"/></svg>` },
    { id: 'duplicates', label: 'Clean up', icon: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3l1.6 4.4L18 9l-4.4 1.6L12 15l-1.6-4.4L6 9l4.4-1.6z"/><path d="M19 15l.8 2.2L22 18l-2.2.8L19 21l-.8-2.2L16 18l2.2-.8z"/><path d="M5 16l.6 1.4L7 18l-1.4.6L5 20l-.6-1.4L3 18l1.4-.6z"/></svg>` },
    { id: 'archive', label: 'Archive', icon: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="4" width="18" height="4" rx="1"/><path d="M5 8v11a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1V8"/><line x1="10" y1="12" x2="14" y2="12"/></svg>` },
    { id: 'trash', label: 'Trash', icon: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><polyline points="3 6 5 6 21 6"/><path d="M19 6l-1 14H6L5 6"/><path d="M10 11v6M14 11v6"/><path d="M9 6V4h6v2"/></svg>` }
  ];

  $: years = topYears($timelineSummary);
  function topYears(days: typeof $timelineSummary) {
    if (!days) return [];
    const counts = new Map<number, number>();
    for (const d of days) counts.set(d.year, (counts.get(d.year) || 0) + d.count);
    return [...counts.entries()].sort((a, b) => b[0] - a[0]).slice(0, 5);
  }

  $: status = statusLine($indexStatus, $faceStatus, $importState.scanning);
  function statusLine(index: typeof $indexStatus, faces: typeof $faceStatus, scanning: boolean) {
    const parts: string[] = [];
    if (index.indexing || scanning) parts.push(index.checked ? `Indexing ${index.checked.toLocaleString('en-US')} checked` : 'Indexing…');
    if (faces?.running) parts.push(faces.processed ? `Finding faces ${faces.processed.toLocaleString('en-US')}` : 'Finding faces…');
    if (parts.length) return { text: parts.join(' · '), busy: true, title: faces?.message || '' };
    if (index.errors) return { text: 'Some folders need attention', busy: false, title: index.errors };
    return { text: 'Everything is up to date', busy: false, title: '' };
  }

  $: stats = $libraryStats;
  // The library folder's own size on disk; its .data index and the app cache are not counted.
  $: used = stats ? stats.folder_bytes ?? stats.library_bytes : 0;
  $: usedPct = stats?.disk_total_bytes ? Math.min(100, (used / stats.disk_total_bytes) * 100) : 0;
</script>

<nav class="sidebar" class:collapsed aria-label="Library">
  <ul class="nav-list">
    {#each nav as item (item.id)}
      {#if item.id === 'duplicates'}
        {#if collapsed}<li><hr /></li>{:else}<li class="section-label">Utilities</li>{/if}
      {/if}
      <li>
        <button class="nav-item" class:active={viewMode === item.id} aria-current={viewMode === item.id ? 'page' : undefined} aria-label={collapsed ? item.label : undefined} title={collapsed ? item.label : undefined} on:click={() => (viewMode = item.id)}>
          <span class="nav-icon">{@html item.icon}</span>
          {#if !collapsed}<span>{item.label}</span>{/if}
        </button>
      </li>
    {/each}
  </ul>

  {#if years.length && !collapsed}
    <div class="section-label">By year</div>
    <ul class="nav-list">
      {#each years as [year, count] (year)}
        <li>
          <button class="year-item" class:active={viewMode === 'photos' && activeYear === year} on:click={() => onYear(year)}>
            <span>{year}</span><span class="count">{count.toLocaleString('en-US')}</span>
          </button>
        </li>
      {/each}
      <li><button class="year-item all-years" on:click={onAllYears}>All years <span aria-hidden="true">→</span></button></li>
    </ul>
  {/if}

  <div class="footer">
    {#if stats && used && !collapsed}
      <div class="storage" title="Size of your photo folder on disk (its .data index is not counted)">
        {#if usedPct}<div class="meter" role="progressbar" aria-label="Disk used by photos" aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(usedPct)}><span style="width: {Math.max(usedPct, 1)}%"></span></div>{/if}
        <span>{formatBytes(used)} used{stats.disk_total_bytes ? ` of ${formatBytes(stats.disk_total_bytes)}` : ''}</span>
      </div>
    {/if}
    <div class="status" title={collapsed ? status.text : status.title} role="status">
      {#if status.busy}
        <svg class="spin" viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"><path d="M21 12a9 9 0 1 1-3-6.7" /></svg>
      {:else}
        <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9" /><polyline points="8 12.5 11 15 16 9.5" /></svg>
      {/if}
      {#if !collapsed}<span>{status.text}</span>{/if}
    </div>
  </div>
</nav>

<style>
  .sidebar {
    width: var(--sidebar-width);
    min-width: var(--sidebar-width);
    height: 100%;
    background: var(--sidebar-bg);
    display: flex;
    flex-direction: column;
    padding: 8px 12px 16px 0;
    flex-shrink: 0;
    overflow-y: auto;
    overflow-x: hidden;
    color: var(--text);
    transition: width 0.2s ease, min-width 0.2s ease;
  }
  .sidebar.collapsed { width: 72px; min-width: 72px; padding: 8px 8px 16px; }
  @media (prefers-reduced-motion: reduce) { .sidebar { transition: none; } }

  .section-label {
    font-size: var(--fs-label);
    font-weight: 500;
    color: var(--muted);
    margin: 16px 0 4px;
    padding-left: 24px;
  }
  hr { border: 0; border-top: 1px solid var(--hairline); margin: 8px 12px; }
  ul { list-style: none; margin: 0; padding: 0; }

  button { font: inherit; color: inherit; background: none; border: 0; cursor: pointer; text-align: left; }
  button:focus-visible { outline: 2px solid var(--accent); outline-offset: -2px; }

  .nav-list { display: flex; flex-direction: column; }
  /* Google-Photos-style row: flush left, pill-rounded on the right. */
  .nav-item, .year-item {
    width: 100%;
    display: flex;
    align-items: center;
    gap: 20px;
    height: 48px;
    padding: 0 16px 0 24px;
    border-radius: 0 999px 999px 0;
    font-size: var(--fs-nav);
    color: var(--text);
    transition: background 0.15s;
  }
  .nav-item:hover, .year-item:hover { background: var(--surface-hover); }
  .nav-item.active, .year-item.active { background: var(--nav-active); color: var(--accent); font-weight: 500; }
  .nav-icon { width: 20px; height: 20px; display: flex; flex-shrink: 0; color: var(--muted); }
  .active .nav-icon { color: var(--accent); }
  .nav-icon :global(svg) { width: 100%; height: 100%; }
  .collapsed .nav-item { justify-content: center; padding: 0; border-radius: 999px; }

  .year-item { height: 36px; justify-content: space-between; font-variant-numeric: tabular-nums; }
  .count { font-size: var(--fs-meta); color: var(--muted); }
  .all-years { color: var(--muted); justify-content: flex-start; gap: 6px; }

  .footer { margin-top: auto; padding: 20px 0 0 24px; display: flex; flex-direction: column; gap: 12px; }
  .collapsed .footer { padding-left: 0; align-items: center; }
  .storage { display: flex; flex-direction: column; gap: 6px; font-size: var(--fs-meta); color: var(--muted); font-variant-numeric: tabular-nums; }
  .meter { height: 4px; border-radius: 2px; background: var(--hairline); overflow: hidden; }
  .meter span { display: block; height: 100%; background: var(--accent); }
  .status { display: flex; align-items: flex-start; line-height: 16px; gap: 8px; font-size: var(--fs-meta); color: var(--muted); min-width: 0; }
  .status span { min-width: 0; }
  .status svg { flex-shrink: 0; }
  .spin { animation: spin 1.2s linear infinite; }
  @keyframes spin { to { transform: rotate(360deg); } }
  @media (prefers-reduced-motion: reduce) { .spin { animation: none; } }
</style>
