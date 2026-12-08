<script lang="ts">
  import PortraitCrop from './PortraitCrop.svelte';
  import Menu from './Menu.svelte';
  import { plural, type MenuItem, type PersonCard } from '../../peopleTypes';

  export let person: PersonCard;
  export let menuItems: MenuItem[] = [];
  export let onOpen: () => void = () => {};
  /** Clicking the name; unnamed people go straight to naming. */
  export let onName: () => void = onOpen;

  $: label = person.user_named ? person.name : 'Add a name';
</script>

<article class="card">
  <div class="avatar-wrap">
    <button class="avatar" on:click={onOpen} aria-label={`Open ${person.user_named ? person.name : 'unnamed person'}, ${plural(person.photo_count, 'photo')}`}>
      <PortraitCrop face={person.cover} expand={1.7} alt="" />
    </button>
    {#if menuItems.length}<div class="more"><Menu items={menuItems} label={`Options for ${label}`} /></div>{/if}
  </div>
  <button class="name" class:unnamed={!person.user_named} on:click={onName}>{label}</button>
</article>

<style>
  .card { min-width: 0; display: flex; flex-direction: column; align-items: center; }
  .avatar-wrap { position: relative; width: 128px; max-width: 100%; aspect-ratio: 1; }
  .avatar { display: block; width: 100%; height: 100%; padding: 0; border: 0; border-radius: 50%; overflow: hidden; background: var(--placeholder); cursor: pointer; position: relative; }
  .avatar::after { content: ''; position: absolute; inset: 0; border-radius: 50%; background: #000; opacity: 0; transition: opacity 150ms ease; pointer-events: none; }
  .avatar:hover::after { opacity: 0.12; }
  .avatar:focus-visible { outline: 2px solid var(--accent); outline-offset: 3px; }
  .more { position: absolute; top: 2px; right: 2px; opacity: 0; transition: opacity 150ms ease; }
  .more :global(.trigger) { margin: 0; background: var(--surface); box-shadow: var(--shadow-soft); border-radius: 50%; }
  .avatar-wrap:hover .more, .more:focus-within, .more:has(:global([aria-expanded="true"])) { opacity: 1; }
  .name { max-width: 100%; margin-top: 10px; padding: 0; border: 0; background: none; font: inherit; font-size: 14px; font-weight: 500; color: var(--text); cursor: pointer; text-align: center; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .name:hover { text-decoration: underline; }
  .name.unnamed { color: var(--muted); font-weight: 400; }
  .name.unnamed:hover { color: var(--accent); }
  .name:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; border-radius: 4px; }
</style>
