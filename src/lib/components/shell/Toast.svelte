<script lang="ts">
  import { fly } from 'svelte/transition';
  import { backOut } from 'svelte/easing';
  import { toast } from '../../actions';
</script>

{#if $toast}
  <div class="toast" role="status" in:fly={{ y: 16, duration: 280, easing: backOut }} out:fly={{ y: 8, duration: 140 }}>
    <span>{$toast.text}</span>
    {#if $toast.action}
      {@const action = $toast.action}
      <button on:click={() => { toast.set(null); action.run(); }}>{action.label}</button>
    {/if}
  </div>
{/if}

<style>
  /* Snackbar, bottom-left like Google Photos. Above the selection bar (z 50) and viewers. */
  .toast {
    position: fixed;
    left: 24px;
    bottom: 24px;
    z-index: 1100;
    display: flex;
    align-items: center;
    gap: 24px;
    min-width: 288px;
    max-width: min(560px, calc(100vw - 48px));
    min-height: 48px;
    padding: 6px 8px 6px 16px;
    background: var(--toast-bg);
    color: var(--toast-text);
    border-radius: 4px;
    box-shadow: var(--shadow-soft);
    font-family: var(--font);
    font-size: 14px;
  }
  span { flex: 1; }
  button {
    font: inherit;
    font-weight: 500;
    background: none;
    border: 0;
    padding: 8px;
    border-radius: 4px;
    cursor: pointer;
    color: var(--toast-action);
  }
  button:hover { background: color-mix(in srgb, var(--toast-action) 12%, transparent); }
  button:focus-visible { outline: 2px solid var(--toast-action); outline-offset: 0; }
</style>
