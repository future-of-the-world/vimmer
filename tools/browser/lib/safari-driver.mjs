// Minimal W3C WebDriver adapter for the shared browser observation script.
// Requires safaridriver --port 4445 and operator-enabled Remote Automation.
// Safari lacks Playwright preload injection: serve a generated instrumented HTML
// fixture with the exact same JS/Wasm bytes. No production files are modified.
import { copyFile, mkdir, readFile, writeFile } from 'node:fs/promises';
import path from 'node:path';
import { execFile, spawn } from 'node:child_process';
import { promisify } from 'node:util';
import { gzipSync } from 'node:zlib';
import { setTimeout as delay } from 'node:timers/promises';
import { fileURLToPath } from 'node:url';

const serverScript = fileURLToPath(new URL('../../../scripts/serve-web.py', import.meta.url));

const exec = promisify(execFile);

async function activateFirefox(pid) {
  // The same application bundle can have another profile running. Never
  // activate by bundle/name when geckodriver has identified our session PID.
  if (!Number.isSafeInteger(pid) || pid <= 0 || pid > 0x7fffffff) {
    throw new Error('Stock Firefox needs a valid WebDriver moz:processID for foreground activation');
  }
  const script = `
ObjC.import('AppKit');
function run(argv) {
  const app = $.NSRunningApplication.runningApplicationWithProcessIdentifier(Number(argv[0]));
  if (app.isNil() || app.isTerminated || ObjC.unwrap(app.bundleIdentifier) !== 'org.mozilla.firefox') {
    throw new Error('WebDriver PID is not a running stock Firefox application');
  }
  if (!app.isActive && !app.activateWithOptions(2)) throw new Error('Could not activate WebDriver Firefox process');
}`;
  await exec('/usr/bin/osascript', ['-l', 'JavaScript', '-e', script, String(pid)]);
}

export function launchSafari(options) {
  return launchWebDriver({ ...options, browserName: 'safari', application: 'Safari',
    driver: process.env.VIMMER_SAFARI_DRIVER || 'http://127.0.0.1:4445' });
}

// Shared classic-WebDriver subset. Stock Firefox uses geckodriver, not
// Playwright's patched Firefox transport. The caller owns the local driver.
export async function launchWebDriver({ output, run, headless, browserName,
  application, driver, binary, reportName = browserName }) {
  if (headless) throw new Error('This WebDriver observation path requires a real headed window.');
  let session;
  let server;
  async function request(endpoint, method = 'GET', body) {
    const response = await fetch(driver + endpoint, {
      method, headers: { 'Content-Type': 'application/json' },
      ...(body === undefined ? {} : { body: JSON.stringify(body) }),
    });
    const { value } = await response.json();
    // A successful script result may itself contain an `error` property.
    // Protocol errors use non-2xx status; do not confuse the two envelopes.
    if (!response.ok) throw new Error(value?.message || `WebDriver HTTP ${response.status}`);
    return value;
  }
  const created = await request('/session', 'POST', { capabilities: { alwaysMatch: {
    browserName, ...(binary ? { 'moz:firefoxOptions': { binary } } : {}),
  } } });
  session = created.sessionId;
  const command = (endpoint, method, body) => request(`/session/${session}${endpoint}`, method, body);
  const fixture = path.join(output, `${reportName}-fixture-${run + 1}`);
  try {
    await command('/timeouts', 'POST', { script: 90000, pageLoad: 90000 });
    await mkdir(fixture, { recursive: true });
  } catch (error) {
    // A constructor failure must not strand a session before the caller has
    // a browser handle to close in its finally block.
    try { await request(`/session/${session}`, 'DELETE'); }
    catch (cleanup) { throw new AggregateError([error, cleanup], 'WebDriver setup and cleanup failed'); }
    throw error;
  }
  let closing;
  const stopped = new AbortController();
  const browser = {
    version: () => created.capabilities.browserVersion,
    browserType: () => ({ name: () => reportName }),
    provenance: { transport: 'W3C WebDriver', binary, sessionId: session, capabilities: created.capabilities },
    close: () => closing ||= (async () => {
      stopped.abort();
      try { await request(`/session/${session}`, 'DELETE'); }
      finally { server?.kill(); }
    })(),
    async newContext({ viewport }) {
      let origin;
      const context = {
        browser: () => browser,
        fixtureUrl: () => origin,
        async addInitScript(probe, options = {}) {
          const source = process.env.VIMMER_WEB_DIR || 'target/web';
          const original = await readFile(path.join(source, 'index.html'), 'utf8');
          // Marionette script evaluation has a separate module map. Export the
          // page's initialized module only in this generated diagnostic fixture;
          // a fresh sandbox import would have uninitialized wasm-bindgen state.
          const html = original.replace('<script type="module">',
            `<script>(${probe.toString()})(${JSON.stringify(options)});</script>\n` +
            '<script type="module">import * as wasm from "./vimmer.js"; window.__vimmerModule = wasm;</script>\n' +
            '<script type="module">');
          await writeFile(path.join(fixture, 'index.html'), html);
          await writeFile(path.join(fixture, 'index.html.gz'), gzipSync(html));
          for (const name of ['vimmer.js', 'vimmer_bg.wasm']) {
            for (const suffix of ['', '.gz', '.br']) {
              try { await copyFile(path.join(source, name + suffix), path.join(fixture, name + suffix)); }
              catch (error) { if (!suffix || error.code !== 'ENOENT') throw error; }
            }
          }
          origin = await new Promise((resolve, reject) => {
            server = spawn('python3', [serverScript, '--port', '0', '--directory', fixture],
              { stdio: ['ignore', 'pipe', 'ignore'] });
            const timeout = setTimeout(() => { server.kill(); reject(new Error(`${application} fixture server did not start`)); }, 10000);
            server.on('error', error => { clearTimeout(timeout); reject(error); });
            server.stdout.on('data', data => {
              const match = data.toString().match(/Vimmer: (http:\/\/[^ ]+)/);
              if (match) { clearTimeout(timeout); resolve(match[1]); }
            });
          });
        },
        async newPage() {
          const page = {
            context: () => context,
            on: () => {}, // This classic-WebDriver subset has no console event stream.
            goto: () => command('/url', 'POST', { url: origin }),
            bringToFront: async () => {
              const handle = await command('/window');
              await command('/window', 'POST', { handle });
              if (browserName === 'firefox' && process.platform === 'darwin') {
                await activateFirefox(created.capabilities['moz:processID']);
              } else {
                await exec('open', ['-a', application]);
              }
              await delay(200);
              if (await page.evaluate(() => document.visibilityState) !== 'visible') {
                throw new Error(`${application} automation document is hidden; select/unminimize its window before retrying.`);
              }
            },
            waitForTimeout: milliseconds => delay(milliseconds, undefined, { signal: stopped.signal }),
            async evaluate(fn, argument) {
              const result = await command('/execute/async', 'POST', {
                script: `const done = arguments[arguments.length - 1]; const value = arguments[0];
                  Promise.resolve().then(() => (${fn.toString()})(value))
                    .then(value => done({ ok: true, value }), error => done({ ok: false, error: String(error) }));`,
                args: [argument ?? null],
              });
              if (!result.ok) throw new Error(result.error);
              return result.value;
            },
            async waitForFunction(fn, argument, { timeout = 30000 } = {}) {
              const deadline = Date.now() + timeout;
              while (Date.now() < deadline) {
                if (await page.evaluate(fn, argument)) return;
                await delay(100);
              }
              throw new Error(`${application} waitForFunction timed out`);
            },
            locator: selector => ({
              count: () => page.evaluate(selector => document.querySelectorAll(selector).length, selector),
              isHidden: () => page.evaluate(selector => {
                const node = document.querySelector(selector);
                return !node || node.hidden || getComputedStyle(node).display === 'none';
              }, selector),
              click: async ({ position }) => {
                await command('/actions', 'POST', { actions: [{ type: 'pointer', id: 'mouse',
                  parameters: { pointerType: 'mouse' }, actions: [
                    { type: 'pointerMove', x: position.x, y: position.y, origin: 'viewport' },
                    { type: 'pointerDown', button: 0 }, { type: 'pointerUp', button: 0 },
                  ] }] });
              },
            }),
            async screenshot({ path: destination }) {
              const png = await command('/screenshot');
              await writeFile(destination, Buffer.from(png, 'base64'));
            },
            async setViewportSize({ width, height }) {
              for (let attempt = 0; attempt < 3; attempt++) {
                const size = await page.evaluate(() => ({ innerWidth, innerHeight, outerWidth, outerHeight }));
                if (size.innerWidth === width && size.innerHeight === height) return;
                await command('/window/rect', 'POST', {
                  width: width + size.outerWidth - size.innerWidth,
                  height: height + size.outerHeight - size.innerHeight,
                });
                await delay(250);
              }
            },
          };
          const special = { Meta: '\uE03D', Control: '\uE009', Escape: '\uE00C',
            Backspace: '\uE003', Delete: '\uE017', Tab: '\uE004', ArrowLeft: '\uE012', ArrowUp: '\uE013',
            ArrowRight: '\uE014', ArrowDown: '\uE015' };
          const keyAction = (type, key) => ({ type, value: special[key] || key });
          const keys = actions => command('/actions', 'POST', { actions: [{ type: 'key', id: 'keyboard', actions }] });
          page.keyboard = {
            down: key => keys([keyAction('keyDown', key)]),
            up: key => keys([keyAction('keyUp', key)]),
            press: async (chord, { delay: duration = 0, batch = true } = {}) => {
              const parts = chord.split('+');
              // Safari 26.6 dropped stand-alone keyUp requests in our trace.
              // Keep ordinary presses in one W3C action sequence; the explicit
              // separate-edge path remains for negative diagnosis only.
              if (batch) {
                return keys([...parts.map(key => keyAction('keyDown', key)),
                  { type: 'pause', duration }, ...parts.toReversed().map(key => keyAction('keyUp', key))]);
              }
              // Keep the pause outside WebDriver's batch when separating edges.
              await keys(parts.map(key => keyAction('keyDown', key)));
              await delay(duration);
              await keys(parts.reverse().map(key => keyAction('keyUp', key)));
            },
          };
          // Request the CSS viewport before navigating to the game.
          await page.setViewportSize(viewport);
          return page;
        },
      };
      return context;
    },
  };
  return browser;
}
