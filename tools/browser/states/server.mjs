// Run after building the web app: node tools/browser/states/server.mjs [port]
import { createServer } from 'node:http';
import { readFileSync } from 'node:fs';
import { extname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { domain, gallery, galleryErrors, site, webglScreens } from './catalog.mjs';

const root = resolve(process.env.WEB_BUILD || fileURLToPath(new URL('../../../target/web/', import.meta.url)));
// Pin HTML to the same manifest even if a new build is published during review.
const files = new Map();
function read(name) {
  if (!files.has(name)) files.set(name, readFileSync(join(root, name), 'utf8'));
  return files.get(name);
}
const assets = JSON.parse(read('asset-manifest.json'));
const paths = new Set(Object.values(assets));
const pages = new Map();
const preview = assets['vimmer-preview-renderer.mjs'];
const galleryJS = assets['gallery/gallery.mjs'];
const store = assets['gallery/draft-store.mjs'];
const tour = read('tour/index.html');
for (const [i, [, heading]] of [...tour.matchAll(/<h2>(.*?)<\/h2>/g)].entries()) {
  site.tour[`lesson-${i + 1}`] = `${i + 1} · ${heading}`;
  site.tour[`practice-${i + 1}`] = `${i + 1} · ${heading} · Try the keys`;
}
for (const sections of [gallery, site]) {
  for (const [group, entries] of Object.entries(sections)) {
    for (const [state, label] of Object.entries(entries)) {
      const loadError =
        group === 'gallery'
          ? galleryErrors[state]
          : group === 'find' && state === 'error'
            ? 'Failed to fetch'
            : undefined;
      pages.set(`/${group}/${state}`, { group, state, label, loadError, gallery: sections === gallery });
    }
  }
}
// Keep diagnostic links working without listing duplicate screens.
const visibleCount = pages.size;
pages.set('/text/font', pages.get('/text/symbol'));
pages.set('/text/mask', pages.get('/text/render'));
pages.set('/text/empty', pages.get('/text/recording'));
for (const state of ['long', 'fit']) pages.set('/text/' + state, pages.get('/text/size'));
for (const [state, example] of Object.entries({
  getter: 'rpc',
  stack: 'rpc',
  uncertain: 'confirming',
  approving: 'confirming',
  declined: 'bill',
})) {
  pages.set('/mint/' + state, { ...pages.get('/mint/' + example), state });
}
for (const [state, example] of Object.entries({
  image: 'complex',
  range: 'complex',
  size: 'complex',
  grid: 'failed',
  vms: 'failed',
})) {
  pages.set('/export/' + state, pages.get('/export/' + example));
}
const escapeHtml = value => value.replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;');
function section([group, entries]) {
  const links = Object.entries(entries).map(([key, label]) => {
    const path = `/${group}/${key}`;
    return `<a href="${path}"><b>${path}</b> ${escapeHtml(label)}</a>`;
  });
  return `<section><h3>${group}</h3>${links.join('')}</section>`;
}
const index = `<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>Vimmer · UI states</title><link rel="icon" href="${assets['assets/vimmy.svg']}"><link rel="stylesheet" href="${assets['typography.css']}">
<style>
body{max-width:78rem;margin:auto;padding:2rem 5%;font:16px/1.5 monospace;color:#303532;background:#edf0e8}
h1{margin:0}h2{font-weight:normal;border-bottom:1px solid #879081}h3{margin:1.4rem 0 .4rem}
input{font:inherit;width:100%;box-sizing:border-box;padding:.75rem;background:white;border:1px solid #879081;border-radius:5px}
a{display:grid;grid-template-columns:minmax(14rem,28%) 1fr;gap:.7rem;text-decoration:none;color:inherit;padding:.42rem .6rem;border-radius:4px;overflow-wrap:anywhere}
a:visited b{color:#72537b}a:hover,a:focus{background:#d4d6d1}b{color:#23624d;font-weight:normal}small{color:#596257}
[hidden],section:not(:has(a:not([hidden]))),article:not(:has(a:not([hidden]))){display:none}
@media(max-width:46rem){a{display:block}b{display:block}}
</style><h1>Vimmer · ${visibleCount} UI states</h1>
<p>Local snapshots · ${['Gallery', 'Vimmer'].map((s, i) => `<a style="display:inline;padding:0;text-decoration:underline" href="#site${i}">${s}</a>`).join(' / ')}</p>
<p><small>Each page shows one state. Use Back to return. Names, amounts and dynamic errors are examples. No live wallet, transactions or external apps.</small></p>
<input type="search" aria-label="Filter states" placeholder="Filter by route or message…">
${[gallery, site]
  .map(
    (groups, i) => `<article id="site${i}">
  <h2>${i ? 'Vimmer' : 'Gallery'}</h2>${Object.entries(groups).map(section).join('')}
</article>`,
  )
  .join('')}
<script>
const search=document.querySelector('input');
function filter(){
  const text=search.value.toLowerCase().trim();
  for(const a of document.querySelectorAll('section a')) a.hidden=!a.textContent.toLowerCase().includes(text);
}
search.oninput=filter;
onpageshow=filter;
</script></html>`;

// Keep production HTML and assets intact. Only the loopback server swaps the
// backends and mounts a driver after the real page's modules have started.
function snapshot(info) {
  const { group, state } = info;
  const canvas = !info.gallery && !['home', 'tour'].includes(group);
  const webgl = group === 'canvas' && Object.hasOwn(webglScreens, state);
  const standalone = webgl || (state === 'missing' && (group === 'home' || group === 'gallery'));
  const file = standalone
    ? '404.html'
    : info.gallery
      ? 'gallery/index.html'
      : canvas
        ? 'canvas/index.html'
        : group === 'tour'
          ? 'tour/index.html'
          : 'index.html';
  let html = read(file).replace(' data-phone-redirect', '');
  if (standalone) {
    if (webgl) {
      html = html
        .replace('404 — Vimmer', 'Vimmer')
        .replace('<h1>Page not found</h1>', '<h1>' + escapeHtml(site.canvas.error) + '</h1>');
      html =
        state === 'error'
          ? html.replace('Vimmy couldn’t find this page', 'Vimmy needs WebGL2 to draw')
          : html.replace('<h1>', '<h1 style="margin-bottom:1.5rem">').replace(/<p>.*?<\/p>/, '');
    }
    if (webgl && state === 'glance') {
      html = html.replace('</style>', 'h1 { font-size: clamp(1.2rem, 4vw, 2rem); }\n  </style>');
    }
    if (webgl && state !== 'error') {
      const art = readFileSync(new URL(`./${state}.svg`, import.meta.url), 'utf8');
      html = html.replace(/<svg[\s\S]*?<\/svg>/, art);
    }
    html = html.replace('<!-- SITE_DOMAIN -->Home', domain);
  } else if (info.gallery) {
    html = html
      .replace(/data-ton-module="[^"]*"/, 'data-ton-module="/mock/gallery.mjs"')
      .replace(/data-mode="[^"]*"/, `data-mode="${state === 'unconfigured' ? 'preview' : 'live'}"`);
    if (state === 'unavailable')
      html = html.replace('data-ton-module="/mock/gallery.mjs"', 'data-ton-module="/mock/unavailable.mjs"');
    // Keep the draft preview loading: the script then never prepares it.
    if (group === 'mint' && state === 'preview-loading')
      html = html.replace(`src="${galleryJS}"`, `src="${galleryJS}?loading"`);
    if (group === 'wallet' && ['picker', 'draft-picker', 'all', 'signing'].includes(state)) {
      html = html.replace('</head>', '<script src="/mock/wallet.js"></script></head>');
    }
    if (state === 'noscript') html = html.replace(/<script[^>]*>[\s\S]*?<\/script>/g, '').replace(/<\/?noscript>/g, '');
  } else if (canvas) {
    // Keep a loading frame or a failed startup still instead of booting Wasm.
    if (['loading', 'missing'].includes(state)) html = html.replace(/<script type="module">[\s\S]*?<\/script>/, '');
    else
      html = html.replace(
        /const readOnly = [^;]+;/,
        `const readOnly = ${group === 'playback' && !['key', 'tap'].includes(state)};`,
      );
  }
  return html
    .replace(
      '<head>',
      `<head><script>window.opener=null; window.open=()=>null;
    const localFetch=window.fetch.bind(window);
    window.fetch=(resource,options)=>new URL(resource.url||resource,location.href).origin===location.origin
      ?localFetch(resource,options):Promise.resolve(new Response(null,{status:404}));
    window.fixture=${JSON.stringify({ ...info, webgl, preview, vimmy: assets['assets/vimmy.vms'] }).replaceAll('<', '\\u003c')};
    for(const event of ['pointerdown','pointermove','mousedown','click','keydown','keyup','beforeinput','cancel'])
      addEventListener(event,e=>{
        if (${standalone}) return;
        if (e.target.closest?.('#detail-name button') && (!e.key || ['Enter',' '].includes(e.key))) return;
        if(e.isTrusted&&!e.metaKey&&!e.ctrlKey&&!e.altKey){e.stopImmediatePropagation();if(!['pointermove','pointerdown'].includes(event))e.preventDefault()}
      },true);
    </script>`,
    )
    .replace('</body>', '<script type="module" src="/mock/page.mjs"></script></body>');
}

for (const name of ['index.html', '404.html', 'gallery/index.html', 'canvas/index.html', galleryJS]) read(name);
const types = {
  '.css': 'text/css',
  '.js': 'text/javascript',
  '.mjs': 'text/javascript',
  '.wasm': 'application/wasm',
  '.svg': 'image/svg+xml',
  '.png': 'image/png',
  '.webp': 'image/webp',
  '.ttf': 'font/ttf',
  '.woff2': 'font/woff2',
};
const scripts = new Set(['gallery', 'page', 'canvas']);
const server = createServer((req, res) => {
  const pathname = req.url.split('?')[0];
  const send = (body, type = 'text/html', code = 200, immutable = false) => {
    res.writeHead(code, {
      'Content-Type': type + (type.startsWith('text/') ? '; charset=utf-8' : ''),
      'Cache-Control': immutable ? 'private, max-age=3600' : 'no-store',
      'Content-Security-Policy':
        "default-src 'self'; script-src 'self' 'unsafe-inline' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; font-src 'self' data:; img-src 'self' data: blob:; connect-src 'self'; form-action 'none'; object-src 'none'; base-uri 'self'",
    });
    res.end(body);
  };
  try {
    if (pathname === '/') return send(index);
    if (pathname === '/favicon.ico') return send('', 'image/x-icon', 204);
    if (pages.has(pathname)) return send(snapshot(pages.get(pathname)));
    // The picker preloads an optional wallet image before a choice is made.
    if (pathname === '/wallet/undefined') return send('', 'image/svg+xml', 204);
    // The gallery Worker answers a minted drawing's byte offer with 204; the mock has no index to fill.
    if (req.method === 'PUT' && /^\/api\/drawings\/[0-9a-f]{64}$/.test(pathname)) return send('', 'text/plain', 204);
    if (pathname === '/mock/wallet.js') {
      const sdk = new URL('../../../ton/node_modules/@tonconnect/ui/dist/tonconnect-ui.min.js', import.meta.url);
      return send(readFileSync(sdk), types['.js']);
    }
    const mock = /^\/mock\/(\w+)\.mjs$/.exec(pathname)?.[1];
    if (mock === 'unavailable')
      return send('throw Error("Failed to fetch dynamically imported module: /gallery/ton-live.mjs")', types['.mjs']);
    if (scripts.has(mock)) return send(readFileSync(new URL(`./${mock}.mjs`, import.meta.url)), types['.mjs']);
    if (pathname === galleryJS) {
      let script = read(pathname).replace(store, '/mock/gallery.mjs');
      if (req.url.includes('?loading'))
        script = script.replace('void preparePreview();', 'void new Promise(() => {});');
      return send(script, types['.mjs']);
    }
    if (paths.has(pathname) && ![store, assets['gallery/ton-live.mjs']].includes(pathname)) {
      return send(readFileSync(join(root, pathname)), types[extname(pathname)] || 'text/plain', 200, true);
    }
    send('Not found', 'text/plain', 404);
  } catch (error) {
    console.error(error);
    send('Snapshot unavailable', 'text/plain', 500);
  }
});
server.listen(Number(process.argv[2] || 4173), '127.0.0.1', () =>
  console.log(`http://127.0.0.1:${server.address().port}/ · ${visibleCount} states`),
);
