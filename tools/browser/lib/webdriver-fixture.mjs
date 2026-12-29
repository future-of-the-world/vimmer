// WebDriver cannot preload the probe. Serve only the instrumented document;
// relay the selected build's module and support assets from the same origin.
import { createServer, request as httpRequest } from 'node:http';
import { request as httpsRequest } from 'node:https';
import { pipeline } from 'node:stream/promises';

export async function startFixture(html, upstream) {
  const server = createServer(async (req, res) => {
    const path = req.url.split('?')[0];
    if (!['GET', 'HEAD'].includes(req.method)) {
      res.writeHead(405).end();
      return;
    }
    if (path === '/' || path === '/index.html') {
      res.writeHead(200, { 'content-type': 'text/html; charset=utf-8', 'cache-control': 'no-store' });
      res.end(req.method === 'HEAD' ? undefined : html);
      return;
    }
    const fingerprinted =
      /^\/_immutable\/[a-f0-9]{32}\/(?:vimmer\.js|vimmer_bg\.wasm|assets\/vimmy\.svg|assets\/doom\/freedoom1\.wad\.zlib)$/.test(
        path,
      );
    const fixed = ['/asset-manifest.json', '/vimmer.js', '/vimmer_bg.wasm', '/assets/vimmy.svg'].includes(path);
    if (!fingerprinted && !fixed) {
      res.writeHead(404).end();
      return;
    }
    const abort = new AbortController();
    res.on('close', () => abort.abort());
    try {
      // Relay the negotiated representation without buffering or decompressing Wasm.
      const url = new URL(fingerprinted ? path : path.slice(1), upstream);
      const request = url.protocol === 'https:' ? httpsRequest : httpRequest;
      const headers = {};
      for (const key of ['accept-encoding', 'if-none-match']) {
        if (req.headers[key]) headers[key] = req.headers[key];
      }
      const asset = await new Promise((resolve, reject) => {
        request(url, { method: req.method, headers, signal: abort.signal }, resolve).on('error', reject).end();
      });
      const reply = {};
      for (const key of ['content-type', 'content-length', 'content-encoding', 'etag', 'vary', 'cache-control']) {
        if (asset.headers[key]) reply[key] = asset.headers[key];
      }
      res.writeHead(asset.statusCode, reply);
      await pipeline(asset, res);
    } catch {
      if (!res.headersSent) res.writeHead(502);
      res.end();
    }
  });
  await new Promise((resolve, reject) => {
    server.once('error', reject);
    server.listen(0, '127.0.0.1', resolve);
  });
  return {
    url: `http://127.0.0.1:${server.address().port}/`,
    close: () =>
      new Promise(resolve => {
        server.close(resolve);
        server.closeAllConnections();
      }),
  };
}
