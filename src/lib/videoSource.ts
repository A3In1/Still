import { isLinux } from './platform';

/** Largest file loaded into memory to play on Linux. */
export const MAX_IN_MEMORY = 512 * 1024 * 1024;
const CHUNK = 4 * 1024 * 1024;

/** The whole file behind `url`, read a chunk at a time. */
export async function readVideo(url: string, signal: AbortSignal): Promise<Blob> {
  const parts: Blob[] = [];
  let type = '';
  for (let start = 0; ; ) {
    const response = await fetch(url, { signal, headers: { Range: `bytes=${start}-${start + CHUNK - 1}` } });
    if (!response.ok) throw new Error('The video could not be read.');
    const part = await response.blob();
    type ||= response.headers.get('Content-Type') ?? part.type;
    parts.push(part);
    start += part.size;
    // "bytes 0-4194303/9000000"; a server that ignores Range sends everything at once.
    const total = response.status === 206 ? Number(response.headers.get('Content-Range')?.split('/')[1]) : start;
    if (Number.isNaN(total)) throw new Error('The video could not be read.');
    if (total > MAX_IN_MEMORY) throw new Error('This video is too large to play in Still on Linux. Open it from its folder instead.');
    if (!part.size || !(start < total)) return new Blob(parts, { type });
  }
}

/**
 * Svelte action, used instead of `src` on every `<video>`. GStreamer, which plays media for the
 * Linux webview, can't open the app's own `gmedia:` and `asset:` addresses, so there the file is
 * handed over as a blob. macOS and Windows stream from the address itself.
 */
export function videoSource(node: HTMLVideoElement, src: string) {
  let abort: AbortController | undefined;
  let blobUrl = '';
  function clear() {
    abort?.abort();
    if (blobUrl) URL.revokeObjectURL(blobUrl);
    blobUrl = '';
  }
  async function set(next: string) {
    src = next;
    clear();
    if (!isLinux || !src || src.startsWith('blob:')) { if (src) node.src = src; else node.removeAttribute('src'); return; }
    node.removeAttribute('src');
    const { signal } = (abort = new AbortController());
    try {
      const blob = await readVideo(src, signal);
      if (signal.aborted) return;
      node.src = blobUrl = URL.createObjectURL(blob);
    } catch (e) {
      if (!signal.aborted) node.dispatchEvent(new ErrorEvent('error', { message: (e as Error).message }));
    }
  }
  void set(src);
  return {
    update(next: string) { if (next !== src) void set(next); },
    destroy() { clear(); node.removeAttribute('src'); node.load(); }
  };
}
