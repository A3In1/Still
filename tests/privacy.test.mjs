// Still promises that nothing leaves your computer. These checks keep the site and the app
// from quietly loading fonts, styles or scripts from other servers again.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { existsSync, readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const read = (p) => readFileSync(join(root, p), 'utf8');

const FONT_HOSTS = /fonts\.googleapis\.com|fonts\.gstatic\.com|use\.typekit\.net|fonts\.bunny\.net/;

/** Parses a CSP string into { directive: [sources] }. */
function parseCsp(csp) {
  return Object.fromEntries(
    csp.split(';').map((d) => d.trim()).filter(Boolean).map((d) => {
      const [name, ...sources] = d.split(/\s+/);
      return [name, sources];
    })
  );
}

/** Every remote URL in src/href attributes and CSS url(). */
function remoteRefs(html) {
  const refs = [];
  for (const m of html.matchAll(/\b(?:src|href)\s*=\s*["'](https?:\/\/[^"']+)/g)) refs.push(m[1]);
  for (const m of html.matchAll(/url\(\s*["']?(https?:\/\/[^"')]+)/g)) refs.push(m[1]);
  return refs;
}

for (const page of ['site/index.html', 'src/app.html']) {
  test(`${page} loads no web fonts from other servers`, () => {
    assert.doesNotMatch(read(page), FONT_HOSTS);
  });

  test(`${page} loads no remote stylesheets, scripts or images`, () => {
    // Plain links to other pages (GitHub) are fine; things the browser fetches on load are not.
    const html = read(page);
    const fetched = [...html.matchAll(/<(link|script|img|source|iframe)\b[^>]*>/g)]
      .map((m) => m[0])
      .filter((tag) => remoteRefs(tag).length > 0);
    assert.deepEqual(fetched, []);
    const styles = [...html.matchAll(/<style>([\s\S]*?)<\/style>/g)].map((m) => m[1]).join('\n');
    assert.deepEqual(remoteRefs(styles), []);
  });
}

test('site fonts are bundled next to the page', () => {
  const html = read('site/index.html');
  const urls = [...html.matchAll(/url\(\s*["']?([^"')]+\.woff2)/g)].map((m) => m[1]);
  assert.ok(urls.length > 0, 'site/index.html should declare an @font-face with a local .woff2');
  for (const u of urls) assert.ok(existsSync(join(root, 'site', u)), `missing site/${u}`);
});

test('site CSP only allows itself, plus the GitHub API for the download button', () => {
  const html = read('site/index.html');
  const meta = html.match(/<meta http-equiv="Content-Security-Policy" content="([^"]+)">/);
  assert.ok(meta, 'site/index.html should set a Content-Security-Policy meta tag');
  const csp = parseCsp(meta[1]);
  assert.deepEqual(csp['default-src'], ["'self'"]);
  assert.deepEqual(csp['font-src'], ["'self'"]);
  assert.deepEqual(csp['connect-src'], ['https://api.github.com']);
  assert.ok(!csp['script-src'].includes("'unsafe-inline'"), 'inline scripts go through hashes');

  // Every inline script must be allowed by hash, or the browser silently drops it.
  const scripts = [...html.matchAll(/<script>([\s\S]*?)<\/script>/g)].map((m) => m[1]);
  assert.ok(scripts.length > 0);
  for (const body of scripts) {
    const hash = `'sha256-${createHash('sha256').update(body).digest('base64')}'`;
    assert.ok(csp['script-src'].includes(hash), `script-src is missing ${hash}; update the CSP after editing an inline script`);
  }
});

test('app CSP allows fonts only from the app itself', () => {
  const conf = JSON.parse(read('src-tauri/tauri.conf.json'));
  const raw = conf.app.security.csp;
  assert.doesNotMatch(raw, FONT_HOSTS);
  const csp = parseCsp(raw);
  assert.deepEqual(csp['font-src'], ["'self'", 'data:']);
  assert.ok(csp['style-src'].every((s) => !s.startsWith('http')), 'style-src should not allow remote stylesheets');
});

test('README network-use list does not mention Google Fonts', () => {
  assert.doesNotMatch(read('README.md'), /Google Fonts/);
});
