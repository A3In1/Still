import { afterEach, describe, expect, it, vi } from 'vitest';
import { MAX_IN_MEMORY, readVideo } from './videoSource';

const signal = new AbortController().signal;
afterEach(() => vi.unstubAllGlobals());

/** A server like the app's `gmedia:` one, sending at most `limit` bytes at a time. */
function serve(file: Uint8Array<ArrayBuffer>, limit: number, total = file.length) {
  const fetch = vi.fn(async (_url: string, init: RequestInit) => {
    const start = Number(/bytes=(\d+)-/.exec((init.headers as Record<string, string>).Range)![1]);
    const body = file.slice(start, start + limit);
    return new Response(body, { status: 206, headers: { 'Content-Type': 'video/mp4', 'Content-Range': `bytes ${start}-${start + body.length - 1}/${total}` } });
  });
  vi.stubGlobal('fetch', fetch);
  return fetch;
}

describe('readVideo', () => {
  it('joins the chunks into the whole file', async () => {
    const file = Uint8Array.from({ length: 1000 }, (_, i) => i % 251);
    const fetch = serve(file, 300);
    const blob = await readVideo('gmedia://localhost/video%2F1', signal);
    expect(new Uint8Array(await blob.arrayBuffer())).toEqual(file);
    expect(blob.type).toBe('video/mp4');
    expect(fetch).toHaveBeenCalledTimes(4);
  });

  it('accepts a server that sends everything at once', async () => {
    vi.stubGlobal('fetch', async () => new Response(new Uint8Array(50)));
    expect((await readVideo('asset://localhost/a.mp4', signal)).size).toBe(50);
  });

  it('refuses a file too large for memory after the first chunk', async () => {
    const fetch = serve(new Uint8Array(1000), 300, MAX_IN_MEMORY + 1);
    await expect(readVideo('x', signal)).rejects.toThrow('too large');
    expect(fetch).toHaveBeenCalledTimes(1);
  });

  it('reports a missing file', async () => {
    vi.stubGlobal('fetch', async () => new Response(null, { status: 404 }));
    await expect(readVideo('x', signal)).rejects.toThrow('could not be read');
  });
});
