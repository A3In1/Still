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
  .toast {
    position: fixed;
    left: 50%;
    bottom: 28px;
    transform: translateX(-50%);
    z-index: 1100;
    display: flex;
    align-items: center;
    gap: 16px;
    max-width: min(560px, calc(100vw - 32px));
    padding: 12px 16px;
    background: var(--text);
    color: var(--bg);
    border-radius: var(--radius-card);
    box-shadow: var(--shadow-soft);
    font-family: var(--font);
    font-size: var(--fs-body);
  }
  button {
    font: inherit;
    font-weight: 600;
    color: inherit;
    background: none;
    border: 0;
    padding: 0;
    cursor: pointer;
    color: var(--accent-soft);
  }
  button:focus-visible { outline: 2px solid var(--bg); outline-offset: 2px; }
</style>
