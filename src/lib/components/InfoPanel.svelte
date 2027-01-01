<script lang="ts">
  import { baseName } from '$lib/platform';
  import { invoke } from '@tauri-apps/api/core';
  import { tick } from 'svelte';
  import { formatBytes, formatDayDate, formatTime, formatDuration } from '../utils';
  import type { Photo } from '../types';
  import { cameraName, cameraRows, exposureLine, videoRows, imageRows, locationRows, descriptionRows, timeZone, type MediaDetails } from '../mediaDetails';
  import 'leaflet/dist/leaflet.css';
  import markerIcon from 'leaflet/dist/images/marker-icon.png';
  import markerIcon2x from 'leaflet/dist/images/marker-icon-2x.png';
  import markerShadow from 'leaflet/dist/images/marker-shadow.png';
  import PortraitCrop from './people/PortraitCrop.svelte';
  import type { FaceRef } from '../peopleTypes';
  import { showToast } from '../actions';

  export let photo: Photo;
  export let onClose: () => void;
  export let onUpdated: (updated: Photo) => void;

  let isEditingDate = false;
  let editDateValue = '';
  let isEditingFileName = false;
  let editFileNameValue = '';
  let isEditingLocation = false;
  let locationSearchQuery = '';

  let mapContainer: HTMLElement;
  let leafletMap: any = null;
  let leafletMarker: any = null;
  let editLat = 0;
  let editLng = 0;

  $: if (photo) {
    isEditingDate = false;
    isEditingFileName = false;
    isEditingLocation = false;
  }

  // Camera/codec details are read from the file itself; anything unknown is simply not shown.
  let details: MediaDetails = {};
  let detailsPath = '';
  $: if (photo && photo.path !== detailsPath) void loadDetails(photo.path);
  async function loadDetails(path: string) {
    detailsPath = path;
    details = {};
    try {
      const result = await invoke<MediaDetails>('get_media_details', { path });
      if (path === detailsPath) details = result ?? {};
    } catch (e) {
      console.error('Failed to read media details:', e);
    }
  }
  $: isVideo = photo.media_type === 'video';
  $: camera = cameraName(details);
  $: cameraList = cameraRows(details);
  $: streamList = isVideo ? videoRows(details) : imageRows(details);
  $: placeList = locationRows(details);
  // Caption is edited in the description field; the other rows (keywords, author…) stay read-only.
  $: aboutList = descriptionRows(details).filter((r) => r.label !== 'Caption');
  $: savedDescription = typeof details.description === 'string' ? details.description : '';
  let descriptionDraft = '';
  $: descriptionDraft = savedDescription;
  async function saveDescription() {
    const path = photo.path;
    const next = descriptionDraft.trim();
    if (next === savedDescription.trim()) return;
    try {
      await invoke('update_image_metadata', { path, newDate: null, newLat: null, newLng: null, newDescription: next });
      if (path === detailsPath) details = { ...details, description: next };
    } catch (e) {
      descriptionDraft = savedDescription;
      showToast({ text: `Couldn’t save the description: ${e}` });
    }
  }
  function descriptionKey(e: KeyboardEvent) {
    if (e.key === 'Enter' && !e.shiftKey) { e.preventDefault(); (e.currentTarget as HTMLElement).blur(); }
    else if (e.key === 'Escape') { e.stopPropagation(); descriptionDraft = savedDescription; (e.currentTarget as HTMLElement).blur(); }
  }

  // People in this photo (face groups), left to right; clicking one opens that person.
  type PhotoPerson = { person_id: number; name: string; user_named: boolean; face: FaceRef };
  let people: PhotoPerson[] = [];
  let peopleFor = -1;
  $: if (photo && photo.id !== peopleFor) void loadPeople(photo.id);
  async function loadPeople(id: number) {
    peopleFor = id;
    people = [];
    try {
      const found = await invoke<PhotoPerson[]>('get_photo_people', { photoId: id });
      if (id === peopleFor) people = found;
    } catch (e) {
      console.error('Failed to load people:', e);
    }
  }
  const openPerson = (id: number) => window.dispatchEvent(new CustomEvent('still:open-person', { detail: id }));

  function useDefaultIcons(L: any) {
    delete (L.Icon.Default.prototype as any)._getIconUrl;
    L.Icon.Default.mergeOptions({ iconRetinaUrl: markerIcon2x, iconUrl: markerIcon, shadowUrl: markerShadow });
  }
  const TILES = 'https://{s}.tile.openstreetmap.org/{z}/{x}/{y}.png';

  /** Small, still map of where the photo was taken (shown whenever it has coordinates). */
  function miniMap(node: HTMLElement, at: [number, number]) {
    let map: any = null;
    let marker: any = null;
    let alive = true;
    void import('leaflet').then((L) => {
      if (!alive) return;
      useDefaultIcons(L);
      map = L.map(node, { zoomControl: false, dragging: false, scrollWheelZoom: false, doubleClickZoom: false, boxZoom: false, keyboard: false, touchZoom: false }).setView(at, 12);
      map.attributionControl.setPrefix(false); // its link would leave the app
      L.tileLayer(TILES, { attribution: '© OpenStreetMap' }).addTo(map);
      marker = L.marker(at).addTo(map);
    });
    return {
      update(next: [number, number]) { at = next; map?.setView(next, 12); marker?.setLatLng(next); },
      destroy() { alive = false; map?.remove(); }
    };
  }
  $: hasCoords = photo.lat != null && photo.lng != null && !(photo.lat === 0 && photo.lng === 0);
  $: zone = timeZone(details);
  $: pairedFile = typeof details.paired_file === 'string' ? details.paired_file : null;
  // Lens and exposure become the camera row's sub-lines; the remaining camera rows follow as key/value.
  $: lensName = cameraList.find((r) => r.label === 'Lens')?.value;
  $: exposure = exposureLine(details);
  $: cameraExtra = cameraList.filter((r) => r.label !== 'Lens' && r.label !== 'Exposure');
  $: fileLine = [
    !isVideo && photo.width && photo.height ? `${+((photo.width * photo.height) / 1e6).toFixed(1)}MP` : '',
    photo.width && photo.height ? `${photo.width} × ${photo.height}` : '',
    photo.size ? formatBytes(photo.size) : ''
  ].filter(Boolean).join(' · ');

  async function saveDate() {
    try {
      const dbDate = editDateValue.replace('T', ' ') + (editDateValue.length === 16 ? ':00' : '');
      await invoke('update_image_metadata', {
        path: photo.path,
        newDate: editDateValue,
        newLat: null,
        newLng: null
      });
      photo = { ...photo, mtime: Math.floor(new Date(dbDate).getTime() / 1000), date_source: 'photo' };
      onUpdated(photo);
      isEditingDate = false;
    } catch (e) {
      showToast({ text: `Couldn’t save the date: ${e}` });
    }
  }

  async function saveFileName() {
    if (!editFileNameValue.trim()) return;
    if (editFileNameValue === baseName(photo.path)) { isEditingFileName = false; return; }
    try {
      const newPath = await invoke<string>('rename_image', {
        oldPath: photo.path,
        newName: editFileNameValue
      });
      photo = { ...photo, path: newPath };
      onUpdated(photo);
      isEditingFileName = false;
    } catch (e) {
      showToast({ text: `Couldn’t rename: ${e}` });
    }
  }

  async function startEditLocation() {
    isEditingLocation = true;
    editLat = photo.lat || 0;
    editLng = photo.lng || 0;
    await tick();
    // The editor's container is recreated each time it opens, so an old map would be detached.
    if (leafletMap && leafletMap.getContainer() !== mapContainer) { leafletMap.remove(); leafletMap = null; }
    if (!leafletMap && mapContainer) {
      const L = await import('leaflet');
      useDefaultIcons(L);
      leafletMap = L.map(mapContainer).setView([editLat || 20, editLng || 77], editLat ? 13 : 4);
      leafletMap.attributionControl.setPrefix(false);
      L.tileLayer(TILES, { attribution: '© OpenStreetMap' }).addTo(leafletMap);
      leafletMarker = L.marker([editLat || 20, editLng || 77], { draggable: true }).addTo(leafletMap);
      leafletMarker.on('dragend', () => { const p = leafletMarker.getLatLng(); editLat = p.lat; editLng = p.lng; });
      leafletMap.on('click', (e: any) => { leafletMarker.setLatLng(e.latlng); editLat = e.latlng.lat; editLng = e.latlng.lng; });
    } else if (leafletMap) {
      leafletMap.setView([editLat || 20, editLng || 77], editLat ? 13 : 4);
      leafletMarker.setLatLng([editLat || 20, editLng || 77]);
    }
  }

  async function searchLocation() {
    if (!locationSearchQuery) return;
    try {
      const res = await fetch(`https://nominatim.openstreetmap.org/search?format=json&q=${encodeURIComponent(locationSearchQuery)}`);
      const data = await res.json();
      if (data?.length > 0) {
        const lat = parseFloat(data[0].lat);
        const lon = parseFloat(data[0].lon);
        editLat = lat; editLng = lon;
        if (leafletMap && leafletMarker) {
          leafletMap.setView([lat, lon], 13);
          leafletMarker.setLatLng([lat, lon]);
        }
      }
    } catch (e) { console.error(e); }
  }

  async function saveLocation() {
    try {
      const res: [string, string] | null = await invoke('update_image_metadata', {
        path: photo.path, newDate: null, newLat: editLat, newLng: editLng
      });
      photo = { ...photo, lat: editLat, lng: editLng, city: res?.[0] ?? photo.city, country: res?.[1] ?? photo.country };
      onUpdated(photo);
      isEditingLocation = false;
    } catch (e) { showToast({ text: `Couldn’t save the location: ${e}` }); }
  }
</script>

<div class="info-panel">
  <div class="panel-header">
    <button class="close-btn" on:click={onClose} aria-label="Close info panel" title="Close (I)">
      <svg viewBox="0 0 24 24" width="20" height="20" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"><line x1="18" y1="6" x2="6" y2="18"/><line x1="6" y1="6" x2="18" y2="18"/></svg>
    </button>
    <h2>Info</h2>
  </div>

  <div class="info-section">
    {#if isVideo}
      {#if savedDescription}<p class="description-text">{savedDescription}</p>{/if}
    {:else}
      <textarea class="description" rows="2" placeholder="Add a description" aria-label="Description" bind:value={descriptionDraft} on:blur={saveDescription} on:keydown={descriptionKey}></textarea>
    {/if}
    {#each aboutList as row (row.label)}
      <div class="info-row"><span class="info-key">{row.label}</span><span class="info-val">{row.value}</span></div>
    {/each}
  </div>

  {#if people.length}
    <div class="info-section">
      <div class="section-title">People</div>
      <ul class="people-row">
        {#each people as person (person.person_id)}
          <li>
            <button class="person" on:click={() => openPerson(person.person_id)} aria-label={person.user_named ? `Open ${person.name}` : 'Open unnamed person'} title={person.user_named ? person.name : 'Add a name'}>
              <span class="avatar"><PortraitCrop face={person.face} expand={1.7} alt="" /></span>
              <span class="person-name" class:unnamed={!person.user_named}>{person.user_named ? person.name : 'Add a name'}</span>
            </button>
          </li>
        {/each}
      </ul>
    </div>
  {/if}

  <div class="info-section">
    <div class="section-title">Details</div>

    <!-- Date -->
    <div class="detail">
      <svg class="detail-icon" viewBox="0 0 24 24" width="22" height="22" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="3" y="5" width="18" height="16" rx="2"/><line x1="3" y1="10" x2="21" y2="10"/><line x1="8" y1="3" x2="8" y2="7"/><line x1="16" y1="3" x2="16" y2="7"/></svg>
      <div class="detail-body">
        {#if isEditingDate}
          <div class="edit-col">
            <input class="edit-input" type="datetime-local" aria-label="Date taken" bind:value={editDateValue} />
            <div class="edit-actions">
              <button class="save-btn" on:click={saveDate}>Save</button>
              <button class="cancel-btn" on:click={() => isEditingDate = false}>Cancel</button>
            </div>
          </div>
        {:else}
          <div class="primary">
            {formatDayDate(photo.mtime)}
            <button class="edit-icon" aria-label="Edit date" on:click={() => {
              isEditingDate = true;
              const taken = new Date(photo.mtime * 1000);
              editDateValue = new Date(taken.getTime() - taken.getTimezoneOffset() * 60000).toISOString().slice(0, 16);
            }}>
              <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"><path d="M11 4H4a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2v-7"/><path d="M18.5 2.5a2.121 2.121 0 0 1 3 3L12 15l-4 1 1-4 9.5-9.5z"/></svg>
            </button>
          </div>
          <div class="secondary">{formatTime(photo.mtime)}{zone ? ` · ${zone}` : ''}</div>
          {#if photo.date_source === 'file'}
            <div class="secondary">Date uncertain: no capture date was found, so this is the file’s own date.</div>
          {:else if photo.date_source === 'google'}
            <div class="secondary">Date from Google Photos</div>
          {/if}
        {/if}
      </div>
    </div>

    <!-- Camera -->
    {#if camera || cameraList.length}
      <div class="detail">
        <svg class="detail-icon" viewBox="0 0 24 24" width="22" height="22" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M4 8h3l2-3h6l2 3h3a1 1 0 0 1 1 1v10a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V9a1 1 0 0 1 1-1z"/><circle cx="12" cy="13.5" r="3.5"/></svg>
        <div class="detail-body">
          <div class="primary">{camera ?? 'Camera'}</div>
          {#if lensName}<div class="secondary">{lensName}</div>{/if}
          {#if exposure}<div class="secondary">{exposure}</div>{/if}
          {#each cameraExtra as row (row.label)}
            <div class="info-row"><span class="info-key">{row.label}</span><span class="info-val">{row.value}</span></div>
          {/each}
        </div>
      </div>
    {/if}

    <!-- File -->
    <div class="detail">
      <svg class="detail-icon" viewBox="0 0 24 24" width="22" height="22" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="3" y="3" width="18" height="18" rx="2"/><circle cx="8.5" cy="8.5" r="1.5"/><polyline points="21 15 16 10 5 21"/></svg>
      <div class="detail-body">
        {#if isEditingFileName}
          <div class="edit-row">
            <input class="edit-input" type="text" aria-label="File name" bind:value={editFileNameValue} on:keydown={e => e.key === 'Enter' && saveFileName()} />
            <button class="save-btn" on:click={saveFileName}>Save</button>
            <button class="cancel-btn" on:click={() => isEditingFileName = false}>Cancel</button>
          </div>
        {:else}
          <div class="primary filename">
            {baseName(photo.path) || 'Unknown'}
            <button class="edit-icon" aria-label="Rename" on:click={() => { isEditingFileName = true; editFileNameValue = baseName(photo.path); }}>
              <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"><path d="M11 4H4a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2v-7"/><path d="M18.5 2.5a2.121 2.121 0 0 1 3 3L12 15l-4 1 1-4 9.5-9.5z"/></svg>
            </button>
          </div>
        {/if}
        {#if fileLine}<div class="secondary">{fileLine}</div>{/if}
        <div class="secondary">{photo.path.split('.').pop()?.toUpperCase()}{photo.hdr ? ' · HDR' : ''}{photo.color_profile ? ` · ${photo.color_profile}` : ''}{photo.media_type === 'video' && photo.duration ? ` · ${formatDuration(photo.duration)}` : ''}</div>
        {#if photo.media_subtype === 'live' || photo.media_subtype === 'motion_embedded'}<div class="secondary">Live Photo{photo.anim_duration_ms ? ` · ${(photo.anim_duration_ms/1000).toFixed(1)} s` : ''}{pairedFile ? ` · with ${pairedFile}` : ''}</div>{/if}
        {#if photo.media_subtype === 'animated'}<div class="secondary">Animated · {photo.frame_count ?? '?'} frames{photo.anim_duration_ms ? ` · ${(photo.anim_duration_ms/1000).toFixed(1)} s` : ''}</div>{/if}
        {#each streamList as row (row.label)}
          <div class="info-row"><span class="info-key">{row.label}</span><span class="info-val">{row.value}</span></div>
        {/each}
        <div class="path-text">{photo.path}</div>
      </div>
    </div>

    <!-- Location -->
    <div class="detail">
      <svg class="detail-icon" viewBox="0 0 24 24" width="22" height="22" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 21s-7-6.2-7-11.5a7 7 0 0 1 14 0C19 14.8 12 21 12 21z"/><circle cx="12" cy="9.5" r="2.5"/></svg>
      <div class="detail-body">
        {#if isEditingLocation}
          <div class="location-editor">
            <div class="loc-search-row">
              <input class="edit-input" type="text" aria-label="Search place" bind:value={locationSearchQuery} placeholder="Search place..." on:keydown={e => e.key === 'Enter' && searchLocation()} />
              <button class="search-btn" on:click={searchLocation}>Search</button>
            </div>
            <div bind:this={mapContainer} class="map-container"></div>
            <div class="edit-actions">
              <button class="save-btn" on:click={saveLocation}>Save</button>
              <button class="cancel-btn" on:click={() => isEditingLocation = false}>Cancel</button>
            </div>
          </div>
        {:else if photo.city || photo.lat}
          <div class="primary">
            {#if photo.city}{photo.city}{:else}{photo.lat?.toFixed(4)}, {photo.lng?.toFixed(4)}{/if}
            <button class="edit-icon" aria-label="Edit location" on:click={startEditLocation}>
              <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"><path d="M11 4H4a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2v-7"/><path d="M18.5 2.5a2.121 2.121 0 0 1 3 3L12 15l-4 1 1-4 9.5-9.5z"/></svg>
            </button>
          </div>
          {#if photo.city && photo.country}<div class="secondary">{photo.country}</div>{/if}
          {#if hasCoords}<div class="mini-map" use:miniMap={[photo.lat ?? 0, photo.lng ?? 0]} aria-label="Map of where this was taken" role="img"></div>{/if}
          {#each placeList as row (row.label)}
            <div class="info-row"><span class="info-key">{row.label}</span><span class="info-val">{row.value}</span></div>
          {/each}
        {:else}
          <button class="add-btn" on:click={startEditLocation}>Add location</button>
        {/if}
      </div>
    </div>
  </div>
</div>

<style>
  .info-panel {
    width: 360px;
    min-width: 360px;
    height: 100%;
    background: var(--surface);
    color: var(--text);
    border-left: 1px solid var(--hairline);
    display: flex;
    flex-direction: column;
    overflow-y: auto;
    box-sizing: border-box;
    font-family: var(--font);
  }
  .panel-header {
    display: flex;
    align-items: center;
    gap: 12px;
    height: 64px;
    padding: 0 16px;
    flex-shrink: 0;
    position: sticky;
    top: 0;
    background: var(--surface);
    z-index: 1;
  }
  .panel-header h2 { margin: 0; font-size: 20px; font-weight: 400; }
  .close-btn, .edit-icon {
    background: none;
    border: 0;
    cursor: pointer;
    color: var(--muted);
    border-radius: var(--radius-control);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    font: inherit;
  }
  .close-btn { padding: 8px; border-radius: 50%; }
  .close-btn:hover, .edit-icon:hover { background: var(--surface-hover); color: var(--text); }
  .close-btn:focus-visible, .edit-icon:focus-visible { outline: 2px solid var(--text); outline-offset: 1px; opacity: 1; }

  .info-section { padding: 8px 24px 16px; }
  .section-title {
    font-size: var(--fs-meta);
    font-weight: 500;
    color: var(--muted);
    margin: 8px 0 16px;
  }
  .detail { display: flex; gap: 20px; margin-bottom: 24px; }
  .detail-icon { flex-shrink: 0; color: var(--muted); margin-top: 1px; }
  .detail-body { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 2px; }
  .primary { font-size: var(--fs-body); color: var(--text); display: flex; align-items: center; gap: 6px; word-break: break-word; }
  .secondary { font-size: var(--fs-meta); color: var(--muted); word-break: break-word; }
  .detail-body .info-row { margin: 4px 0 0; }
  .info-row { display: flex; align-items: flex-start; gap: 8px; margin-bottom: 6px; }
  .info-key { font-size: var(--fs-meta); color: var(--muted); width: 104px; flex-shrink: 0; padding-top: 1px; }
  .info-val {
    font-size: var(--fs-body);
    color: var(--text);
    word-break: break-word;
    display: flex;
    align-items: center;
    gap: 6px;
    flex: 1;
  }
  .filename { word-break: break-all; }
  .path-text { font-size: var(--fs-meta); color: var(--muted); word-break: break-all; margin-top: 4px; }
  .add-btn {
    background: none;
    border: 1px dashed var(--hairline);
    border-radius: var(--radius-control);
    color: var(--muted);
    cursor: pointer;
    font: inherit;
    font-size: var(--fs-meta);
    padding: 5px 10px;
    align-self: flex-start;
  }
  .add-btn:hover { color: var(--text); border-color: var(--muted); }
  .add-btn:focus-visible { outline: 2px solid var(--text); outline-offset: 1px; }

  .edit-icon { opacity: 0; transition: opacity 0.15s; flex-shrink: 0; padding: 3px; }
  .detail:hover .edit-icon, .edit-icon:focus-visible { opacity: 1; }

  .edit-col { display: flex; flex-direction: column; gap: 8px; }
  .edit-row { display: flex; align-items: center; gap: 6px; flex-wrap: wrap; }
  .edit-input {
    background: var(--search-bg);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-control);
    padding: 7px 10px;
    font: inherit;
    font-size: var(--fs-body);
    color: var(--text);
    outline: none;
    width: 100%;
    box-sizing: border-box;
    color-scheme: inherit;
  }
  .edit-input:focus { border-color: var(--accent); }
  .edit-actions { display: flex; gap: 6px; }
  .save-btn, .cancel-btn, .search-btn {
    font: inherit;
    font-size: var(--fs-meta);
    border-radius: var(--radius-control);
    padding: 6px 12px;
    cursor: pointer;
    white-space: nowrap;
    border: 1px solid var(--hairline);
    background: var(--bg);
    color: var(--text);
  }
  .save-btn { background: var(--accent); color: var(--on-accent, #fff); border-color: var(--accent); font-weight: 500; }
  .save-btn:hover { opacity: 0.85; }
  .cancel-btn:hover, .search-btn:hover { background: var(--surface-hover); }
  .location-editor { display: flex; flex-direction: column; gap: 10px; }
  .loc-search-row { display: flex; gap: 6px; }
  .loc-search-row .edit-input { flex: 1; }
  .description {
    width: 100%; box-sizing: border-box; resize: vertical; min-height: 40px;
    font: inherit; font-size: var(--fs-body); color: var(--text); background: transparent;
    border: 0; border-bottom: 1px solid var(--hairline); padding: 8px 0; margin-bottom: 8px;
  }
  .description::placeholder { color: var(--muted); }
  .description:focus { outline: none; border-bottom: 2px solid var(--accent); padding-bottom: 7px; }
  .description-text { margin: 0 0 8px; font-size: var(--fs-body); white-space: pre-wrap; }
  .people-row { list-style: none; margin: 0; padding: 0; display: flex; flex-wrap: wrap; gap: 12px; }
  .person { display: flex; flex-direction: column; align-items: center; gap: 6px; width: 64px; padding: 0; background: none; border: 0; color: var(--text); font: inherit; cursor: pointer; }
  .avatar { width: 48px; height: 48px; border-radius: 50%; overflow: hidden; display: block; background: var(--placeholder); }
  .person:hover .avatar { filter: brightness(0.92); }
  .person:focus-visible { outline: none; }
  .person:focus-visible .avatar { outline: 2px solid var(--accent); outline-offset: 2px; }
  .person-name { font-size: var(--fs-label); max-width: 64px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .person-name.unnamed { color: var(--accent); }
  .mini-map { width: 100%; height: 160px; margin: 8px 0; border-radius: var(--radius-control); overflow: hidden; border: 1px solid var(--hairline); z-index: 0; }
  .map-container { width: 100%; height: 180px; overflow: hidden; border: 1px solid var(--hairline); }
</style>
