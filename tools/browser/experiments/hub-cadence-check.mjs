// Headed Safari/Chrome cadence diagnosis. Generated fixtures only; production stays unchanged.
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { copyFile, mkdir, readFile, writeFile } from 'node:fs/promises';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright';
import path from 'node:path';
import { gzipSync } from 'node:zlib';
import { setTimeout as delay } from 'node:timers/promises';
import { installProbe } from '../lib/browser-probe.mjs';
import { launchSafari } from '../lib/safari-driver.mjs';
import { servedBuild } from '../lib/build-identity.mjs';

const engine = process.argv[2] || 'safari';
assert(['safari', 'chrome'].includes(engine));
const viewport = { width: Number(process.env.VIMMER_WIDTH || 960), height: Number(process.env.VIMMER_HEIGHT || 640) };
assert(viewport.width >= 440 && viewport.width <= 3840 && viewport.height >= 320 && viewport.height <= 2160);
const output = path.resolve(process.env.VIMMER_RESULTS || `target/${engine}-hub-check`);
const milliseconds = Number(process.env.VIMMER_SAMPLE_MS || 6000);
assert(milliseconds >= 2000 && milliseconds <= 60000);
await mkdir(output, { recursive: true });
const report = { browser: engine, viewport, phases: [], errors: [], buildSha256: await servedBuild('http://127.0.0.1:8000/') };
let browser, server, origin;
const fixture = path.join(output, engine === 'safari' ? 'safari-fixture-1' : 'chrome-fixture');
const quantiles = values => {
  const sorted = values.toSorted((a, b) => a - b);
  const q = f => sorted.length ? sorted[Math.min(sorted.length - 1, Math.ceil(sorted.length * f) - 1)] : null;
  return { count: sorted.length, p50: q(.5), p95: q(.95), p99: q(.99), max: q(1) };
};
let page;
try {
  browser = engine === 'safari' ? await launchSafari({ output, run: 0, headless: false })
    : await chromium.launch({ channel: 'chrome', headless: false });
  report.version = browser.version();
  const context = await browser.newContext({ viewport, deviceScaleFactor: 2 });
  const navigationProbe = new Function(`(${installProbe.toString()})();
    window.__focusHistory=[];window.__keyEvents=[];
    for(const type of ['keydown','keyup'])addEventListener(type,e=>{if(['h','l'].includes(e.key)&&window.__keyEvents.length<128)window.__keyEvents.push({type:e.type,key:e.key,code:e.code,repeat:e.repeat,trusted:e.isTrusted,at:performance.now()});},true);
    for(const type of ['focus','blur','visibilitychange']) addEventListener(type,e=>{
      if(window.__focusHistory.length<128)window.__focusHistory.push({type:e.type,at:performance.now(),target:e.target.tagName||'window',active:document.activeElement?.tagName,focused:document.hasFocus(),visibility:document.visibilityState});
    },true);`);
  let gameHtml;
  if (engine === 'safari') {
    await context.addInitScript(navigationProbe);
    gameHtml = await readFile(path.join(fixture, 'index.html'), 'utf8');
  } else {
    await mkdir(fixture, { recursive: true });
    for (const name of ['vimmer.js', 'vimmer_bg.wasm']) await copyFile(path.join('target/web', name), path.join(fixture, name));
    gameHtml = (await readFile('target/web/index.html', 'utf8')).replace('<script type="module">', `<script>(${navigationProbe.toString()})();</script>\n<script type="module">`);
    await writeFile(path.join(fixture, 'index.html'), gameHtml);
    origin = await new Promise((resolve, reject) => {
      server = spawn('python3', ['scripts/serve-web.py', '--directory', fixture, '--port', '0'], { stdio: ['ignore', 'pipe', 'ignore'] });
      const timeout = setTimeout(() => { server.kill(); reject(Error('Fixture server startup timeout')); }, 10000);
      server.on('error', error => { clearTimeout(timeout); reject(error); });
      server.stdout.on('data', data => { const match = data.toString().match(/Vimmer: (http:\/\/[^ ]+)/); if (match) { clearTimeout(timeout); resolve(match[1]); } });
    });
  }
  const controlShell = `<!doctype html><meta charset="utf-8"><title>Vimmer cadence control</title>
<style>html,body{margin:0;width:100%;height:100%;overflow:hidden;background:#d4d6d1}canvas{display:block;width:100%;height:100%;outline:none}</style>
<canvas tabindex="0"></canvas>`;
  const rafHtml = `${controlShell}<script>(${navigationProbe.toString()})();
const canvas=document.querySelector('canvas');canvas.width=innerWidth*devicePixelRatio;canvas.height=innerHeight*devicePixelRatio;
window.__control={kind:'raf-only'};function frame(){requestAnimationFrame(frame)}requestAnimationFrame(frame);</script>`;
  const controlHtml = `${controlShell}<script>(${navigationProbe.toString()})();
const canvas=document.querySelector('canvas');canvas.width=innerWidth*devicePixelRatio;canvas.height=innerHeight*devicePixelRatio;
const gl=canvas.getContext('webgl2',{antialias:false});if(!gl)throw Error('Control requires WebGL2');
window.__control={attributes:gl.getContextAttributes(),samples:gl.getParameter(gl.SAMPLES)};
function frame(t){gl.disable(gl.SCISSOR_TEST);gl.clearColor(212/255,214/255,209/255,1);gl.clear(gl.COLOR_BUFFER_BIT);
gl.enable(gl.SCISSOR_TEST);gl.scissor(Math.floor(canvas.width/2+80*Math.sin(t/300)),Math.floor(canvas.height/2),60,60);
gl.clearColor(48/255,53/255,50/255,1);gl.clear(gl.COLOR_BUFFER_BIT);requestAnimationFrame(frame)}requestAnimationFrame(frame);
</script>`;
  report.fixtureSha256 = createHash('sha256').update(await readFile(path.join(fixture, 'vimmer_bg.wasm'))).digest('hex');
  assert.equal(report.fixtureSha256, report.buildSha256, 'Fixture bytes differ from served production');
  page = await context.newPage();
  async function navigate(html, game) {
    await writeFile(path.join(fixture, 'index.html'), html);
    await writeFile(path.join(fixture, 'index.html.gz'), gzipSync(html));
    await page.goto(origin);
    await page.bringToFront();
    await page.waitForFunction(game ? () => window.__vimmerProbe?.firstDrawMs !== null && window.__vimmerProbe?.firstDrawMs !== undefined
      : () => Boolean(window.__control), null, { timeout: 90000 });
    await delay(1500);
    await page.locator('canvas').click({ position: { x: viewport.width / 2, y: viewport.height / 2 } });
    // Readiness only: no unfocused sample is promoted into a foreground result.
    await page.waitForFunction(() => document.visibilityState === 'visible' && document.hasFocus(), null, { timeout: 20000 });
    await page.evaluate(() => {
      window.__focusEvents = [];
      for (const event of ['focus', 'blur', 'visibilitychange']) addEventListener(event, e => {
        if (window.__focusEvents.length < 128) window.__focusEvents.push({ type: e.type, at: performance.now(), focused: document.hasFocus(), visibility: document.visibilityState });
      }, true);
    });
  }
  async function phase(name, move = false) {
    const before = await page.evaluate(() => {
      const c = document.querySelector('canvas'), r = c.getBoundingClientRect();
      window.__focusEvents = [];
      window.__keyEvents = [];
      window.__vimmerProbe.beginPhase();
      return { css: [r.width, r.height], backing: [c.width, c.height], dpr: devicePixelRatio,
        focused: document.hasFocus(), visibility: document.visibilityState, userAgent: navigator.userAgent,
        screen: [screen.width, screen.height], control: window.__control || null, started: performance.now() };
    });
    assert.deepEqual(before.css, [viewport.width, viewport.height]);
    assert.deepEqual(before.backing, before.css.map(n => n * before.dpr));
    assert(before.focused && before.visibility === 'visible');
    if (move) {
      const end = Date.now() + milliseconds;
      // One-cell taps with complete releases stay inside the hub's portals.
      do {
        for (const key of ['h', 'l']) {
          await page.keyboard.press(key, { delay: 80 });
          await delay(250);
        }
      } while (Date.now() < end);
    } else await delay(milliseconds);
    const raw = await page.evaluate(() => {
      const p = window.__vimmerProbe; p.phase = false;
      return { frames: p.frameSamples(), frameCount: p.frameCount, gl: p.gl, renderer: p.renderer,
        maxWasmBytes: p.maxWasmBytes, runtimeErrors: p.runtimeErrors, focusEvents: window.__focusEvents, keyEvents: window.__keyEvents,
        focused: document.hasFocus(), visibility: document.visibilityState, ended: performance.now() };
    });
    await writeFile(path.join(output, `${name}.json`), JSON.stringify({ before, ...raw }) + '\n');
    const intervals = raw.frames.slice(1).map((f, i) => f.timestamp - raw.frames[i].timestamp);
    const span = raw.frames.at(-1).timestamp - raw.frames[0].timestamp;
    const result = { name, accepted: false, admission: before, finalFocus: raw.focused, finalVisibility: raw.visibility,
      focusEvents: raw.focusEvents, rafMs: quantiles(intervals), callbackWallMs: quantiles(raw.frames.map(f => f.cpuMs)),
      callbackHz: (raw.frames.length - 1) * 1000 / span, renderer: raw.renderer,
      drawsPerCallback: raw.gl.draws / raw.frames.length, gl: raw.gl, errors: raw.runtimeErrors };
    report.phases.push(result);
    assert(raw.frameCount <= 8192, 'Probe overflow');
    assert(raw.focused && raw.visibility === 'visible' && !raw.focusEvents.some(e => !e.focused || e.visibility !== 'visible'), 'Focus changed: reject foreground result');
    assert.deepEqual(raw.runtimeErrors, []);
    if (move) {
      assert(raw.keyEvents.length < 128, 'Key event log full: reject moving fixture');
      const downs = raw.keyEvents.filter(e => e.type === 'keydown');
      const ups = raw.keyEvents.filter(e => e.type === 'keyup');
      assert(downs.length >= 4 && downs.length === ups.length, 'Driver did not release all movement keys; reject moving fixture');
      assert.deepEqual(downs.map(e => e.code), ups.map(e => e.code));
    }
    result.accepted = true;
    console.log(JSON.stringify(result));
    await page.screenshot({ path: path.join(output, `${name}.png`) });
  }
  await navigate(rafHtml, false);
  await phase('raf-only-control');
  await navigate(controlHtml, false);
  await phase('webgl-control-before');
  await navigate(gameHtml, true);
  await phase('game-hub-idle');
  await phase('game-hub-moving', true);
  await navigate(controlHtml, false);
  await phase('webgl-control-after');
  report.passed = true;
} catch (error) {
  report.errors.push(error.stack || String(error));
  if (page) {
    report.failureAdmission = await page.evaluate(() => ({ focused: document.hasFocus(), visibility: document.visibilityState,
      activeElement: document.activeElement?.tagName, focusHistory: window.__focusHistory, inner: [innerWidth, innerHeight], dpr: devicePixelRatio })).catch(String);
    await page.screenshot({ path: path.join(output, 'failure.png') }).catch(() => {});
  }
  throw error;
} finally {
  await writeFile(path.join(output, 'results.json'), JSON.stringify(report, null, 2) + '\n');
  try { await browser?.close(); } finally { server?.kill(); }
}
