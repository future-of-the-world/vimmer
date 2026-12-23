import assert from 'node:assert/strict';
import { chromium, devices } from 'playwright';
import { checkCanvasGestures } from '../lib/canvas-gestures.mjs';
import { checkMobilePlaybackSpeed } from '../lib/canvas-playback.mjs';

const base = new URL(process.env.VIMMER_URL || 'http://127.0.0.1:8000');
const desktop = 'https://vimmer.dev';
const gallery = 'https://vimmers.dev';
const manifestResponse = await fetch(new URL('/asset-manifest.json', base));
assert(manifestResponse.ok);
const assets = await manifestResponse.json();
const handoff = assets['drawing-handoff.mjs'];
const previewEngine = assets['vimmer_preview_engine.js'];
const fixtureModule = '/handoff-test-backend.mjs';
const draftStore = assets['vimmers/draft-store.mjs'];
assert(handoff && previewEngine && draftStore);
const browser = await chromium.launch({ channel: 'chrome', headless: true });
async function openContext(options, {holdDraftChecks = false, failedModule = false} = {}) {
  const context = await browser.newContext(options);
  await context.addInitScript(() => {
    window.addEventListener('message', event => {
      if (event.data?.type === 'drawing') window.receivedDrawing = event.data.drawing;
    });
  });
  // Run on distinct production origins without hitting either public deployment.
  await context.route('**/*', async route => {
    const url = new URL(route.request().url());
    if (url.origin !== desktop && url.origin !== gallery) return route.abort();
    if (url.pathname === '/large-drawing-test' && url.origin === desktop) {
      return route.fulfill({ contentType: 'text/html', body: `
        <button data-shape="wide">Send large drawing</button>
        <button data-shape="dense">Send dense drawing</button>
        <button data-shape="diamond">Send diamond</button>
        <button data-shape="scaled-diamond">Send scaled diamond</button>
        <script type="module">
          import { galleryPage, sendDrawing } from '${handoff}';
          import init, { compile_vms } from '${previewEngine}';
          function dots(dense) {
            // Use the full Canvas budget for the dense rectangle.
            const count = dense ? 32768 : 3000;
            const bytes = new Uint8Array(3 + count);
            bytes.set([86, 77, 65]);
            // Each row starts at x=0, then successive dots are one or two half-cells apart.
            const columns = dense ? 256 : count;
            for (let i = 0; i < count; i++) {
              bytes[3 + i] = i % columns === 0 ? 224 : dense ? 0 : 16;
            }
            return bytes;
          }
          for (const button of document.querySelectorAll('button')) {
            button.onclick = () => {
              let length;
              sendDrawing(galleryPage, async () => {
                const shape = button.dataset.shape;
                let bytes;
                if (shape.endsWith('diamond')) {
                  await init();
                  const charge = shape === 'diamond' ? 'a' : 'd';
                  bytes = compile_vms(\`\${charge};kl;\${charge};jl;\${charge};hj;\${charge};hk;\`);
                } else {
                  bytes = dots(shape === 'dense');
                }
                length = bytes.byteLength;
                return { kind: 'vma', data: bytes.buffer };
              }).then(() => { document.body.dataset.sent = length; });
            };
          }
        </script>` });
    }
    // Only the browser harness supplies fixture drawings. Release HTML and code use the chain.
    if (url.origin === gallery && url.pathname === fixtureModule) {
      if (failedModule) return route.fulfill({ contentType: 'text/javascript',
        body: 'throw Error("Failed to fetch dynamically imported module")' });
      return route.fulfill({ contentType: 'text/javascript', body: `
        import init, { compile_vms } from '${previewEngine}';
        await init();
        const vimmy = await (await fetch('${assets['assets/vimmy.vms']}')).text();
        const accounts = [
          { key: 'first', address: 'test-first-account', network: 'testnet' },
          { key: 'second', address: 'test-second-wallet', network: 'testnet' },
        ];
        const items = [
          { id: 'vimmy', handle: 'vimmy', bytes: compile_vms(vimmy), ownerKey: 'first' },
          { id: 'diamond', handle: 'a small diamond', bytes: compile_vms('a;kl;a;jl;a;hj;a;hk;'), ownerKey: 'second' },
        ];
        // The diamond as minted from another browser, keyed by its content hash.
        const diamondId = Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256', items[1].bytes)),
          byte => byte.toString(16).padStart(2, '0')).join('');
        const holdDraftChecks = ${holdDraftChecks};
        let active = window.restoreWallet ? accounts[1] : holdDraftChecks ? null : accounts[0];
        let minted = null;
        export const mintBudget = { bytes: 8192, strokes: 1024 };
        export const reader = {
          address: 'test-handoff', network: 'testnet',
          prepareMint: async (_bytes,handle) => {
            if (!holdDraftChecks) throw new Error('Unexpected mint review');
            if (window.blockedClaim) throw Object.assign(new Error(), {mintCode:'DRAWING_CLAIMED'});
            if (!window.autoQuote) await new Promise(resolve => { window.releaseDraftQuote = resolve; });
            const hash = new Uint8Array(await crypto.subtle.digest('SHA-256', _bytes));
            window.claimId = Array.from(hash, byte => byte.toString(16).padStart(2,'0')).join('');
            const price = window.newPrice ?? 50_000_000n;
            return {id:BigInt('0x' + window.claimId), price, message:{address:window.controller,amount:String(price + 200_000_000n),payload:handle}};
          },
          search: window.coreFind ? async (prefix,after,cache,signal) => {
            (window.searches ??= []).push([prefix,after ?? null]);
            if (prefix==='slow') await new Promise((resolve,reject) => signal.addEventListener('abort',()=>{
              window.searchAborted = true;
              reject(signal.reason);
            }));
            if (prefix==='error') throw Error('Search unavailable');
            const names = prefix==='batch' ? Array.from({length:51},(_,i)=>'Batch'+String(i).padStart(2,'0'))
              : ['Cat','Catfish','Dog'];
            const matches = names.filter(name=>name.toLowerCase().startsWith(prefix) && (!after || name.toLowerCase()>after));
            return {items:matches.slice(0,50).map(handle=>({...items[1],handle,id:handle})),
              after:matches.length>50 ? matches[49].toLowerCase() : null};
          } : undefined,
          page: async (offset,owner) => {
            (window.archiveRequests ??= []).push([offset, owner ?? null]);
            if (holdDraftChecks) await new Promise(resolve => { window.releaseArchivePage = resolve; });
            if (window.paginateArchive && offset === 0) return { items: [], offset: 100, done: false };
            const rows = window.emptyWalletShelf ? [] : items.filter(item => !owner || item.ownerKey === owner);
            if (window.batchArchive) return {done:true, items:Array.from({length:51}, (_,i) =>
              ({...items[1], id:'batch'+i, handle:'Batch'+i}))};
            if (window.archiveMint) rows.push({...window.archiveMint, bytes:items[1].bytes});
            return { items:rows, done:true };
          },
          drawings: async (matches,cache) => Promise.all(matches.map(async item => {
            (window.artRequests ??= []).push(item.id);
            if (item.id === 'batch50') await new Promise(resolve => { window.releaseLastDrawing = resolve; });
            const key = ['test', item.id];
            const bytes = await cache.get(key);
            if (!bytes) await cache.put(key, item.bytes);
            else window.artCacheHit = true;
            return {...item, bytes:bytes ?? item.bytes};
          })),
          discoverMints: async payer => {
            if (!window.historyCase) return [];
            const bytes = items[1].bytes;
            const hash = new Uint8Array(await crypto.subtle.digest('SHA-256',bytes));
            const id = Array.from(hash,b=>b.toString(16).padStart(2,'0')).join('');
            return [{id,payer,handle:'Recovered',bytes,token:'aaa',validUntil:1}];
          },
          mintOutcome: async id => {
            if (window.historyCase==='name' && !window.outageSeen) {
              window.outageSeen=true;
              throw Error('RPC unavailable');
            }
            await new Promise(resolve=>{window.releaseOutcome=resolve;});
            const item = window.historyCase==='drawing' ? {id:id.toString(16).padStart(64,'0'),
              ownerKey:'first',handle:'Winner',bytes:items[1].bytes,address:'other-wallet-nft'} : null;
            return {state:window.historyCase,item};
          },
          confirmedMint: async id => {
            window.claimReads = (window.claimReads ?? 0) + 1;
            if (window.failClaimRead) throw Error('RPC unavailable');
            if (window.claimedDrawing && id === BigInt('0x' + diamondId))
              return {id:diamondId, handle:'Taken_diamond', ownerKey:'second', address:'other-wallet-nft', bytes:items[1].bytes};
            if (window.archiveMint && BigInt('0x'+window.archiveMint.id) === id)
              return {...window.archiveMint, bytes:items[1].bytes};
            if (window.holdConfirmation) await new Promise(resolve => { window.releaseConfirmation = resolve; });
            if (window.recoverMint && id === BigInt('0x' + window.recoverMint.id)) {
              return {...window.recoverMint, bytes:items[1].bytes};
            }
            return minted && id === BigInt('0x' + minted.id) ? minted : null;
          },
        };
        export const hasWalletSession = () => !!active;
        export const createWallet = async update => {
          update(active);
          return {
            disconnect: () => { active = null; update(null); },
            open: () => {
              const connect = () => { active = accounts[1]; update(active); };
              if (!holdDraftChecks) return connect();
              const picker = document.createElement('div');
              picker.setAttribute('role', 'dialog');
              picker.setAttribute('aria-modal', 'true');
              picker.setAttribute('aria-label', 'TON wallet picker');
              const choose = document.createElement('button');
              choose.textContent = 'Choose test wallet';
              picker.append(choose);
              const close = () => {
                document.body.removeEventListener('keydown', onKey);
                picker.remove();
              };
              const onKey = event => { if (event.key === 'Escape') close(); };
              document.body.addEventListener('keydown', onKey);
              choose.onclick = () => { close(); connect(); };
              document.getElementById('tc-widget-root').append(picker);
            },
            send: async (message,payer,options) => {
              if (payer !== active?.key) throw Error('Wrong wallet');
              if (holdDraftChecks) {
                if (window.failBeforeSend) throw Object.assign(new Error(), {name:'WalletNotConnectedError'});
                if (window.declineMint) throw Object.assign(new Error(), {name:'UserRejectsError'});
                (window.mintSends ??= []).push([message.payload, message.amount, options.validUntil]);
                if (window.holdDelivery) await new Promise(resolve => { window.deliver = resolve; });
                options.onRequestSent();
                if (window.rejectMintSubmission) throw new Error('Wallet balance request failed: HTTP 403');
                const signing = document.createElement('div');
                signing.setAttribute('role', 'dialog');
                signing.setAttribute('aria-modal', 'true');
                signing.setAttribute('aria-label', 'TON signing');
                signing.textContent = 'Confirm in your wallet';
                document.getElementById('tc-widget-root').append(signing);
                await new Promise(resolve => { window.approveMint = resolve; });
                signing.remove();
                minted = { id: window.claimId, handle: message.payload, bytes: items[1].bytes, ownerKey: payer, address: 'test-mint' };
                return;
              }
              throw Error('Unexpected transaction');
            },
          };
        };
      ` });
    }
    const pathname = url.origin === gallery && url.pathname === '/' ? '/vimmers' : url.pathname;
    const response = await route.fetch({ url: new URL(pathname + url.search, base).href });
    if (url.origin === gallery && url.pathname === '/') {
      const body = (await response.text())
        .replace(/data-mode="[^"]*"/, 'data-mode="live"')
        .replace(/data-ton-module="[^"]*"/, `data-ton-module="${fixtureModule}"`);
      return route.fulfill({ response, body });
    }
    await route.fulfill({ response });
  });
  return context;
}

try {
  const context = await openContext();
  const samples = await context.newPage();
  // Seed the same origin with the database the retired gallery used.
  const seed = `${gallery}/legacy-mint-test`;
  await samples.route(seed, route => route.fulfill({ contentType: 'text/html', body: '<title>Legacy mint fixture</title>' }));
  await samples.goto(seed);
  await samples.evaluate(() => new Promise((resolve, reject) => {
    const request = indexedDB.open('vimmers-mock-mints', 1);
    request.onupgradeneeded = () => request.result.createObjectStore('drawings', { autoIncrement: true });
    request.onerror = () => reject(request.error);
    request.onsuccess = () => {
      const db = request.result;
      const tx = db.transaction('drawings', 'readwrite');
      tx.objectStore('drawings').add({ handle: 'Legacy_local_drawing', bytes: Uint8Array.of(86, 77, 65, 1, 0, 0, 0) });
      tx.oncomplete = () => { db.close(); resolve(); };
      tx.onabort = () => { db.close(); reject(tx.error); };
    };
  }));
  await samples.addInitScript(() => {
    window.legacyMintAccess = [];
    for (const method of ['open', 'deleteDatabase']) {
      const original = IDBFactory.prototype[method];
      IDBFactory.prototype[method] = function (name, ...args) {
        if (name === 'vimmers-mock-mints') window.legacyMintAccess.push(method);
        return original.call(this, name, ...args);
      };
    }
  });
  await samples.goto(`${gallery}/?offers=demo&v=9b37ccf`);
  await samples.getByRole('listitem', { name: 'vimmy', exact: true }).waitFor();
  assert.equal(samples.url(), `${gallery}/`);
  await samples.goto(`${gallery}/?offers=demo&v=9b37ccf&keep=ok&offers=other#anchor`);
  await samples.getByRole('listitem', { name: 'vimmy', exact: true }).waitFor();
  assert.equal(samples.url(), `${gallery}/?keep=ok&offers=other#anchor`);
  assert.equal(await samples.locator('#drawings li[aria-label="Legacy_local_drawing"]').count(), 0);
  assert.deepEqual(await samples.evaluate(() => window.legacyMintAccess), [], 'never open or delete old local mints');
  const reset = samples.getByRole('button', { name: 'Reset wallet connection' });
  assert.equal(await reset.textContent(), 'Reset');
  await reset.click();
  const reconnect = samples.getByRole('button', { name: 'Connect', exact: true });
  await reconnect.waitFor();
  await samples.locator('body:not([data-wallet-connected]) #wallet-button:enabled').waitFor();
  assert.equal(await samples.locator('#shelf-status').textContent(), '', 'Connect needs no duplicate note in My');
  await reconnect.click();
  await samples.getByRole('listitem', { name: 'a small diamond', exact: true }).waitFor();
  assert.equal(await samples.getByRole('listitem', { name: 'vimmy', exact: true }).count(), 0);
  assert.equal(await samples.locator('#shelf-status').textContent(), '', 'owned cards need no count in My');
  await samples.getByRole('button', { name: 'Find', exact: true }).click();
  await samples.getByRole('textbox', { name: 'Find by name' }).fill('vimmy');
  const vimmyCard = samples.getByRole('listitem', { name: 'vimmy', exact: true });
  await vimmyCard.click();
  assert.deepEqual(await samples.evaluate(() => window.archiveRequests), [[0,'first'],[0,'second'],[0,null]]);
  assert.deepEqual(await samples.evaluate(() => window.artRequests), ['vimmy','diamond','vimmy']);
  assert(await samples.evaluate(() => window.artCacheHit), 'verified bytes can be reused across views');
  assert.equal(await samples.locator('#offers, #drawing-offers, #trade-status').count(), 0);
  const preview = samples.getByRole('button', { name: 'Open in Canvas' });
  await samples.locator('#detail-picture[aria-disabled=false]').waitFor();
  assert(await preview.evaluate(el => document.activeElement === el));
  await samples.keyboard.press('k');
  assert(await samples.locator('#detail-ton').evaluate(el => document.activeElement === el));
  await samples.keyboard.press('j');
  const [canvas] = await Promise.all([
    samples.waitForEvent('popup'), samples.keyboard.press('Enter'),
  ]);
  assert.equal(canvas.url(), desktop + '/canvas?from=vimmers');
  await canvas.locator('#canvas-loading').waitFor({ state: 'detached', timeout: 60000 });
  assert(await canvas.locator('#error').isHidden());
  assert(await canvas.locator('#canvas-zoom').isHidden(), 'desktop Canvas has no mobile zoom controls');
  assert(await canvas.locator('#canvas-speed').isHidden(), 'desktop Canvas has no mobile speed button');
  assert(await canvas.locator('#canvas-map').isHidden(), 'desktop Canvas has no mobile Fullmap button');
  assert.equal(await canvas.evaluate(() => window.opener), null);
  const receivedBytes = page => page.evaluate(() => {
    if (window.receivedDrawing?.kind === 'vma') return Array.from(new Uint8Array(window.receivedDrawing.data));
  });
  const sampleBytes = await receivedBytes(canvas);
  assert(sampleBytes?.length, 'Draw hands the fixture drawing to Canvas as VMA');
  if (await canvas.locator('#sound-hint').isVisible()) {
    await canvas.keyboard.press('Enter');
    await canvas.locator('#sound-hint').waitFor({ state: 'hidden' });
  }
  const wasm = await canvas.evaluateHandle(() => import(document.querySelector('#vimmer').dataset.module));
  await canvas.waitForFunction(w => !(w.canvas_key_scope() & 32), wasm);
  // Finish playback in the headless popup before exporting its ink.
  await canvas.bringToFront();
  for (let i = 0; i < 4; i++) {
    await canvas.keyboard.press('Shift', { delay: 75 });
    await canvas.waitForTimeout(100);
  }
  await canvas.waitForFunction(w => Boolean(w.canvas_key_scope() & 32), wasm, { timeout: 90000 });
  await canvas.keyboard.press('e');
  const exportSvg = canvas.locator('#drawing-preview svg');
  await exportSvg.waitFor();
  const fittedSize = svg => svg.evaluate(node => {
    const { width, height } = node.viewBox.baseVal;
    const { a, d } = node.getScreenCTM();
    return [width * a, height * d].map(Math.round);
  });
  const exportSize = await fittedSize(exportSvg);
  const [vimmyDraft] = await Promise.all([
    canvas.waitForEvent('popup'), canvas.getByRole('button', { name: 'Make it yours (opens Vimmers in a new tab)' }).click(),
  ]);
  const vimmyName = vimmyDraft.getByRole('textbox', { name: 'Name' });
  await vimmyName.waitFor();
  const vimmyArtwork = vimmyDraft.getByRole('img', { name: 'Preview of drawing draft' });
  await vimmyArtwork.locator('path').first().waitFor({ state: 'attached' });
  assert.deepEqual(await fittedSize(vimmyArtwork), exportSize, 'Vimmy fills the same space in both previews');
  assert.equal(await vimmyDraft.evaluate(() => window.opener), null);
  await canvas.close();
  assert.equal(await vimmyDraft.getByRole('button', { name: 'Edit', exact: true }).count(), 0);
  assert(await vimmyName.evaluate(input => document.activeElement === input && !input.readOnly),
    'the name is ready for typing as soon as the draft opens');
  await vimmyDraft.keyboard.type('Test_Vimmy');
  assert.equal(await vimmyName.inputValue(), 'Test_Vimmy');
  await vimmyDraft.close();
  await samples.close();

  const mobile = await openContext(devices['iPhone 13']);
  async function openMobileSample(name) {
    const mobileGallery = await mobile.newPage();
    await mobileGallery.goto(gallery);
    await mobileGallery.getByRole('button', { name: 'Find', exact: true }).tap();
    await mobileGallery.getByRole('textbox', { name: 'Find by name' }).fill(name);
    await mobileGallery.getByRole('listitem', { name, exact: true }).tap();
    const [viewer] = await Promise.all([
      mobileGallery.waitForEvent('popup'), mobileGallery.getByRole('button', { name: 'Open in Canvas', exact: true }).tap(),
    ]);
    assert.equal(viewer.url(), desktop + '/canvas?from=vimmers');
    return viewer;
  }
  const speedViewer = await openMobileSample('vimmy');
  await checkMobilePlaybackSpeed(speedViewer);
  const speedError = speedViewer.locator('#error');
  assert(await speedError.isHidden(), await speedError.textContent());
  await speedViewer.close();

  const viewer = await openMobileSample('a small diamond');
  await viewer.locator('#canvas-loading').waitFor({ state: 'detached', timeout: 60000 });
  const mobileError = viewer.locator('#error');
  assert(await mobileError.isHidden(), await mobileError.textContent());
  assert((await receivedBytes(viewer))?.length);
  assert(await viewer.locator('#sound-hint').isHidden());
  const mobileWasm = await viewer.evaluateHandle(() => import(document.querySelector('#vimmer').dataset.module));
  await viewer.waitForFunction(w => !(w.canvas_key_scope() & 32), mobileWasm);
  await viewer.waitForFunction(w => Boolean(w.canvas_key_scope() & 32), mobileWasm);
  await viewer.setViewportSize({ width: 844, height: 390 });
  const surface = viewer.locator('#vimmer');
  assert(await surface.evaluate(canvas => {
    canvas.focus();
    const { width, height } = canvas.getBoundingClientRect();
    return width > 0 && height > 0 && canvas.inert && document.activeElement !== canvas &&
      document.elementFromPoint(width / 2, height / 2) !== canvas;
  }));
  await viewer.touchscreen.tap(420, 190);
  await checkCanvasGestures(viewer);
  for (const key of ['Tab', 'j', 'e', 't', 'Escape']) await viewer.keyboard.press(key);
  assert.equal(viewer.url(), desktop + '/canvas?from=vimmers');
  assert(await viewer.locator('#drawing-export').isHidden());
  assert(await viewer.locator('#canvas-text').isHidden());
  assert(await surface.evaluate(canvas => document.activeElement !== canvas));
  await mobile.close();

  const sender = await context.newPage();
  await sender.goto(desktop + '/large-drawing-test');
  async function openFixtureDraft(button, source = sender) {
    const [page] = await Promise.all([
      source.waitForEvent('popup'), source.getByRole('button', { name: button, exact: true }).click(),
    ]);
    const dialog = page.getByRole('dialog', { name: 'Drawing draft' });
    const name = dialog.getByRole('textbox', { name: 'Name' });
    await name.waitFor();
    return { page, dialog, name, mint: dialog.getByRole('button', { name: 'Mint', exact: true }) };
  }
  async function artGeometry(svg) {
    await svg.locator('path').first().waitFor({ state: 'attached' });
    const artwork = await svg.evaluate(node => {
      const { width, height } = node.viewBox.baseVal;
      const box = node.getBoundingClientRect();
      const { a, d } = node.getScreenCTM();
      return {
        occupied: [width * a / box.width, height * d / box.height],
        scale: [a, d],
        geometry: [node.getAttribute('viewBox'), node.innerHTML],
      };
    });
    assert(Math.abs(artwork.scale[0] - artwork.scale[1]) < 0.00001, 'the artwork is not stretched');
    assert(Math.abs(Math.max(...artwork.occupied) - 1) < 0.001, 'the whole drawing fits against its limiting edge');
    return artwork.geometry;
  }
  async function checkDrawingSize(pane, width, height) {
    const label = pane.getByRole('note', { name: `Drawing size: ${width} by ${height} Vimmer cells` });
    await label.waitFor();
    assert.equal(await label.textContent(), `${width} × ${height}`);
    const gaps = await label.evaluate(element => {
      const label = element.getBoundingClientRect();
      const preview = element.parentElement.getBoundingClientRect();
      return [preview.right - label.right, preview.bottom - label.bottom];
    });
    assert(gaps.every(gap => gap > 0 && gap < 16), 'size sits inside the bottom-right corner');
  }
  const { page: target, dialog: draft, name, mint } = await openFixtureDraft('Send large drawing');
  const draftArtwork = dialog => dialog.getByRole('img', { name: 'Preview of drawing draft' });
  await artGeometry(draftArtwork(draft));
  // 3,000 dots one cell apart cover 2,999¾ × ¾ cells including the pen radius.
  await checkDrawingSize(draft, 3000, 1);
  const viewport = target.viewportSize();
  await target.setViewportSize({ width: 390, height: 640 });
  await checkDrawingSize(draft, 3000, 1);
  await target.setViewportSize(viewport);
  assert.equal(target.url(), gallery + '/');
  assert.equal(await target.evaluate(() => window.opener), null);
  await sender.waitForFunction(() => Number(document.body.dataset.sent) === 3003);
  assert(await mint.isDisabled());
  await name.click();
  await name.fill('   ');
  assert(await mint.isDisabled(), 'whitespace alone cannot advance the draft');
  await name.fill('Large_drawing');
  await mint.click();
  await draft.getByText('Drawing too complex').waitFor();
  assert(await draft.isVisible(), 'preflight rejection leaves the draft open');
  assert.equal(await name.inputValue(), 'Large_drawing');
  await target.close();
  for (const [button, width, height] of [
    ['Send dense drawing', 129, 65],
    ['Send diamond', 5, 5],
  ]) {
    const test = await openFixtureDraft(button);
    const artwork = draftArtwork(test.dialog);
    await artGeometry(artwork);
    await checkDrawingSize(test.dialog, width, height);
    if (button === 'Send diamond') {
      const scaled = await openFixtureDraft('Send scaled diamond');
      await checkDrawingSize(scaled.dialog, 13, 13);
      assert.deepEqual(await fittedSize(draftArtwork(scaled.dialog)), await fittedSize(artwork),
        'the badge distinguishes diamonds that fit at the same displayed size');
      await scaled.name.click();
      assert(await scaled.name.isEditable());
      await scaled.name.fill('Backdrop_draft');
      await scaled.page.mouse.click(2, 2);
      await scaled.dialog.waitFor({ state: 'hidden' });
      const shelved = scaled.page.getByRole('listitem', { name: 'Backdrop_draft', exact: true });
      await shelved.getByText('DRAFT', { exact: true }).waitFor();
      await shelved.click();
      await scaled.dialog.waitFor();
      const [reopened] = await Promise.all([
        scaled.page.waitForEvent('popup'), scaled.dialog.getByRole('button', {name:'Open in Canvas'}).click(),
      ]);
      await reopened.waitForFunction(() => window.receivedDrawing?.kind === 'vma');
      assert.deepEqual(await receivedBytes(reopened), await receivedBytes(scaled.page));
      await reopened.close();
      await scaled.page.close();
    }
    await test.page.close();
  }
  const storedContext = await openContext({viewport:{width:1440,height:900}});
  const storedSender = await storedContext.newPage();
  await storedSender.goto(desktop + '/large-drawing-test');
  async function waitForSavedName(page, name) {
    await page.waitForFunction(async ([url, name]) => {
      const { loadDrafts } = await import(url);
      return (await loadDrafts()).some(record => record.handle === name);
    }, [draftStore, name]);
  }
  const firstStored = await openFixtureDraft('Send diamond', storedSender);
  await firstStored.name.fill('Saved_Diamond');
  await waitForSavedName(firstStored.page, 'Saved_Diamond');
  const secondStored = await openFixtureDraft('Send scaled diamond', storedSender);
  await secondStored.name.fill('Saved_Scaled');
  await waitForSavedName(secondStored.page, 'Saved_Scaled');
  await secondStored.page.reload();
  const savedCard = secondStored.page.getByRole('listitem', {name:'Saved_Diamond', exact:true});
  await savedCard.getByText('DRAFT', {exact:true}).waitFor();
  const scaledCard = secondStored.page.getByRole('listitem', {name:'Saved_Scaled', exact:true});
  await scaledCard.waitFor();
  assert(await secondStored.dialog.isHidden(), 'stored drafts return as My cards, not an open dialog');
  const columns = await secondStored.page.locator('#drawings').evaluate(grid => getComputedStyle(grid).gridTemplateColumns.split(' '));
  assert.equal(columns.length, 3, 'restore the mock gallery desktop grid with three tracks');
  const walletCard = secondStored.page.getByRole('listitem', {name:'vimmy', exact:true});
  await walletCard.waitFor();
  const draftWidth = (await savedCard.boundingBox()).width;
  assert(Math.abs(draftWidth - (await walletCard.boundingBox()).width) < 1);
  await secondStored.page.getByRole('button', {name:'Find', exact:true}).click();
  await secondStored.page.getByRole('textbox', {name:'Find by name'}).fill('vimmy');
  assert(await savedCard.isHidden(), 'local drafts do not appear in Find');
  assert(Math.abs(draftWidth - (await walletCard.boundingBox()).width) < 1, 'a lone search result keeps the old card width');
  await secondStored.page.getByRole('button', {name:'My', exact:true}).click();
  await savedCard.press('Enter');
  assert.equal(await secondStored.name.inputValue(), 'Saved_Diamond');
  await checkDrawingSize(secondStored.dialog, 5, 5);
  const discard = secondStored.dialog.getByRole('button', {name:'Discard', exact:true});
  await discard.click();
  await secondStored.dialog.waitFor({state:'hidden'});
  await savedCard.waitFor({state:'detached'});
  await scaledCard.waitFor();
  const draftsOnly = await storedContext.newPage();
  await draftsOnly.addInitScript(() => { window.emptyWalletShelf = true; });
  await draftsOnly.goto(gallery);
  await draftsOnly.getByRole('listitem', {name:'Saved_Scaled', exact:true}).waitFor();
  await draftsOnly.waitForFunction(() => window.archiveRequests?.length);
  assert.equal(await draftsOnly.locator('#shelf-status').textContent(), '');
  // A stale editor from before deletion cannot recreate the discarded draft by renaming it.
  await firstStored.name.fill('Stale_name');
  const savedNames = async page => page.evaluate(async url =>
    (await (await import(url)).loadDrafts()).map(record => record.handle), draftStore);
  assert.deepEqual(await savedNames(firstStored.page), ['Saved_Scaled']);

  await scaledCard.press('Enter');
  await secondStored.mint.and(secondStored.dialog.locator('button:enabled')).waitFor();
  await secondStored.name.press('Enter');
  const keyboard = secondStored.page.keyboard;
  const isFocused = locator => locator.evaluate(element => document.activeElement === element);
  assert(await isFocused(secondStored.mint), 'finishing name entry focuses the non-destructive action');
  await keyboard.press('j');
  assert(await isFocused(discard), 'j reaches Discard');
  assert.equal(await discard.evaluate(el => getComputedStyle(el).backgroundColor), 'rgb(121, 63, 56)');
  await keyboard.press('k');
  assert(await isFocused(secondStored.mint), 'k returns to Mint');
  await keyboard.press('j');
  await keyboard.press('Enter');
  await secondStored.dialog.waitFor({state:'hidden'});
  await secondStored.page.reload();
  await walletCard.waitFor();
  assert.deepEqual(await savedNames(secondStored.page), [], 'click and keyboard deletions survive a reload');
  assert(await scaledCard.isHidden());
  await draftsOnly.reload();
  await draftsOnly.getByText('No drawings found for this wallet', {exact:true}).waitFor();
  await storedContext.close();

  const slow = await openContext({viewport:{width:390,height:640}}, {holdDraftChecks:true});
  const loadingGallery = await slow.newPage();
  await loadingGallery.addInitScript(() => { window.paginateArchive = true; });
  await loadingGallery.goto(gallery);
  await loadingGallery.locator('#wallet-button:enabled').waitFor();
  assert.equal(await loadingGallery.evaluate(() => window.archiveRequests), undefined, 'disconnected My skips discovery');
  const myFilter = loadingGallery.getByRole('button', { name: 'My', exact: true });
  const findFilter = loadingGallery.getByRole('button', { name: 'Find', exact: true });
  const findName = loadingGallery.getByRole('textbox', { name: 'Find by name' });
  const archiveStatus = loadingGallery.locator('#shelf-status');
  assert.equal(await archiveStatus.textContent(), '', 'My starts without a loading note');
  await findFilter.click();
  await findName.fill('vimmy');
  assert.equal(await archiveStatus.textContent(), '', 'Find stays quiet during index loading');
  await myFilter.click();
  assert(await findName.isHidden(), 'My and Find work during index loading');
  assert.equal(await archiveStatus.textContent(), '');
  await findFilter.click();
  assert.equal(await findName.inputValue(), 'vimmy');
  await loadingGallery.waitForFunction(() => typeof window.releaseArchivePage === 'function');
  assert.equal(await archiveStatus.textContent(), '', 'no loading note or premature empty result in Find');
  assert.equal(await loadingGallery.getByText('Scan next page', {exact:false}).count(), 0);
  await loadingGallery.evaluate(() => {
    const resolve = window.releaseArchivePage;
    delete window.releaseArchivePage;
    resolve();
  });
  assert(await findName.isEditable(), 'Find stays usable while pages load');
  await loadingGallery.waitForFunction(() => typeof window.releaseArchivePage === 'function');
  assert.equal(await archiveStatus.textContent(), '', 'no note while the next page loads');
  assert.equal(await loadingGallery.locator('#retry-page').count(), 0, 'no retry button');
  await loadingGallery.evaluate(() => window.releaseArchivePage());
  await loadingGallery.getByRole('listitem', { name: 'vimmy', exact: true }).waitFor();
  assert.deepEqual(await loadingGallery.evaluate(() => window.archiveRequests), [[0,null],[100,null]]);
  assert.deepEqual(await loadingGallery.evaluate(() => window.artRequests), ['vimmy'], 'only matching artwork is read');
  await findName.fill('missing');
  await loadingGallery.getByText('No names start with missing', {exact:true}).waitFor();
  assert.equal(await loadingGallery.getByRole('link', { name: 'Testnet contract', exact: false }).count(), 0);
  assert.equal(await loadingGallery.getByRole('button', { name: 'Refresh', exact: true }).count(), 0);
  await loadingGallery.close();

  const batches = await slow.newPage();
  await batches.addInitScript(() => { window.batchArchive = true; });
  await batches.goto(gallery);
  await batches.locator('#wallet-button:enabled').waitFor();
  await batches.getByRole('button', { name:'Find', exact:true }).click();
  await batches.getByRole('textbox', { name:'Find by name' }).fill('Batch');
  await batches.waitForFunction(() => window.releaseArchivePage);
  await batches.evaluate(() => window.releaseArchivePage());
  await batches.waitForFunction(() => window.releaseLastDrawing);
  await batches.getByRole('listitem', { name:'Batch49', exact:true }).waitFor();
  assert.equal(await batches.getByRole('listitem', { name:'Batch50', exact:true }).count(), 0);
  await batches.evaluate(() => window.releaseLastDrawing());
  await batches.getByRole('listitem', { name:'Batch50', exact:true }).waitFor();
  await batches.close();

  const search = await slow.newPage();
  await search.addInitScript(() => { window.coreFind = true; });
  await search.goto(gallery);
  await search.locator('#wallet-button:enabled').waitFor();
  await search.getByRole('button',{name:'Find',exact:true}).click();
  const input = search.getByRole('textbox',{name:'Find by name'});
  const match = name => search.getByRole('listitem',{name,exact:true});
  await input.fill('bad?');
  await input.fill('');
  await search.waitForTimeout(350);
  assert.equal(await search.evaluate(()=>window.searches),undefined);
  await input.fill('s');
  await input.fill('slow');
  await search.waitForFunction(()=>window.searches?.length);
  await input.fill('CaT');
  await match('Catfish').waitFor();
  assert(await search.evaluate(()=>window.searchAborted));
  await input.press('Enter');
  assert(await isFocused(match('Cat')));
  await input.fill('catf');
  await search.waitForTimeout(350);
  assert(await match('Cat').isHidden());
  assert.deepEqual(await search.evaluate(()=>window.searches),[['slow',null],['cat',null]]);
  await input.fill('batch');
  await match('Batch49').waitFor();
  assert.equal(await match('Batch50').count(),0);
  await match('Batch49').scrollIntoViewIfNeeded();
  await match('Batch50').waitFor();
  assert.deepEqual(await search.evaluate(()=>window.searches.slice(-2)),[['batch',null],['batch','batch49']]);
  await input.fill('missing');
  await search.getByText('No names start with missing',{exact:true}).waitFor();
  await input.fill('error');
  await search.getByText('Could not load drawings — reload page',{exact:true}).waitFor();
  assert.equal(await search.evaluate(()=>window.archiveRequests),undefined);
  await search.close();

  const slowSender = await slow.newPage();
  await slowSender.goto(desktop + '/large-drawing-test');
  const delayed = await openFixtureDraft('Send diamond', slowSender);
  await checkDrawingSize(delayed.dialog, 5, 5);
  const connect = delayed.dialog.getByRole('button', { name: 'Connect', exact: true });
  await connect.and(delayed.dialog.locator('button:enabled')).waitFor();
  assert(await delayed.name.isEditable(), 'the draft name is editable without a verified collection');
  assert.equal(await delayed.dialog.getByRole('button').count(), 3, 'preview, Connect and Discard');
  assert(await delayed.dialog.locator('#draft-note').isHidden(), 'no testnet notice above Connect');
  await delayed.name.fill('   ');
  assert(await connect.isEnabled(), 'connecting does not require a valid draft name or verified collection');
  const layout = await delayed.dialog.evaluate(dialog => {
    const rect = id => dialog.querySelector('#' + id).getBoundingClientRect();
    const name = rect('draft-name-input'), action = rect('draft-action');
    return { left: action.left - name.left, right: action.right - name.right, gap: action.top - name.bottom };
  });
  assert(Math.abs(layout.left) < 1 && Math.abs(layout.right) < 1, 'Connect aligns with both edges of the name field');
  assert(layout.gap >= 8, 'there is space for the focus outline');

  await delayed.name.fill('Before_TON');
  const delayedDiscard = delayed.dialog.getByRole('button', {name:'Discard', exact:true});
  const background = locator => locator.evaluate(element => getComputedStyle(element).backgroundColor);
  const transparent = 'rgba(0, 0, 0, 0)';
  await delayedDiscard.hover(); // Park the pointer here while the name field still owns focus.
  assert(await isFocused(delayed.name));
  assert.equal(await background(connect), transparent, 'Connect has no permanent highlight');
  assert.equal(await background(delayedDiscard), transparent, 'hover alone does not highlight Discard');
  await delayed.name.press('Escape');
  assert(await delayed.dialog.isVisible(), 'the first Escape leaves the name field, not the dialog');
  assert(await isFocused(connect));
  assert.equal(await background(connect), 'rgb(53, 59, 52)');
  assert.equal(await background(delayedDiscard), transparent, 'only the focused button is highlighted');
  await delayed.page.keyboard.press('Escape');
  await delayed.dialog.waitFor({ state: 'hidden' });
  assert.equal(await delayed.page.getByRole('button', { name: 'My', exact: true }).getAttribute('aria-pressed'), 'true');
  const draftCard = delayed.page.getByRole('listitem', { name: 'Before_TON', exact: true });
  assert.equal(await draftCard.locator('.drawing-mark').textContent(), 'DRAFT');
  assert(await draftCard.evaluate(element => document.activeElement === element), 'Esc focuses the draft card in My');
  await delayed.page.keyboard.press('Enter');
  await delayed.name.waitFor();
  assert.equal(await delayed.name.inputValue(), 'Before_TON');

  const picker = delayed.dialog.getByRole('dialog', { name: 'TON wallet picker' });
  await connect.click();
  await picker.waitFor();
  await delayed.page.keyboard.press('Escape');
  await picker.waitFor({ state: 'hidden' });
  assert(await delayed.dialog.isVisible(), 'Esc dismisses only the wallet picker');
  assert.equal(await delayed.name.inputValue(), 'Before_TON');
  await connect.click();
  await picker.getByRole('button', { name: 'Choose test wallet' }).click();
  await picker.waitFor({ state: 'hidden' });
  assert(await delayed.dialog.isVisible(), 'connecting keeps the draft open');
  assert.equal(await delayed.dialog.getByRole('button', {name:/Switch wallet/}).count(), 0);
  assert.equal(await delayed.name.inputValue(), 'Before_TON');
  assert(await delayed.mint.isEnabled(), 'mint can request a quote while the archive loads');
  assert(await delayed.dialog.locator('#draft-note').isHidden(), 'the draft opens without a note');
  await delayed.name.press('Escape');
  assert(await isFocused(delayed.mint), 'Escape reaches Mint while the archive loads');
  assert.equal(await delayed.dialog.evaluate(element => getComputedStyle(element).outlineStyle), 'none');
  await delayed.page.keyboard.press('Escape');
  await delayed.dialog.waitFor({state:'hidden'});
  assert(await isFocused(draftCard), 'Escape closes the draft without activating Discard');
  await delayed.page.keyboard.press('Enter');
  await delayed.name.waitFor();
  await delayed.page.waitForFunction(() => typeof window.releaseArchivePage === 'function');
  await delayed.page.evaluate(() => window.releaseArchivePage());
  await delayed.mint.and(delayed.dialog.locator('button:enabled')).waitFor();
  await delayed.name.fill('');
  assert(await delayed.mint.isDisabled(), 'a blank name disables mint even after verification');
  await delayed.name.press('Escape');
  assert(await isFocused(delayedDiscard), 'a blank name skips the disabled button');
  assert.equal(await background(delayedDiscard), 'rgb(121, 63, 56)');
  await delayed.name.click();
  await delayed.name.fill('Before_TON');
  await delayed.name.press('Escape');
  assert(await isFocused(delayed.mint), 'Escape prefers Mint once enabled');
  await delayed.mint.click();
  await delayed.page.waitForFunction(() => typeof window.releaseDraftQuote === 'function');
  assert(await delayed.mint.isDisabled(), 'mint waits for the quote');
  await delayed.name.click();
  await delayed.name.fill('During_quote');
  await delayed.page.evaluate(() => {
    const resolve = window.releaseDraftQuote;
    delete window.releaseDraftQuote;
    resolve();
  });
  await delayed.mint.click(); // The outdated quote must not turn this into Open wallet.
  await delayed.page.waitForFunction(() => typeof window.releaseDraftQuote === 'function');
  await delayed.page.evaluate(() => window.releaseDraftQuote());
  const openWallet = delayed.dialog.getByRole('button', {name:'Open wallet', exact:true});
  const breakdown = delayed.dialog.locator('#draft-note dl');
  await breakdown.waitFor();
  assert.deepEqual(await breakdown.locator('dt, dd').allTextContents(), [
    'Attached (testnet)', '0.25 TON', 'Mint fee', '0.05 TON', 'Execution + storage', '0.2 TON',
  ]);
  assert(await breakdown.evaluate(list => {
    const rects = selector => [...list.querySelectorAll(selector)].map(part => part.getBoundingClientRect());
    const amounts = rects('dd span:first-child');
    const units = rects('dd span:last-child');
    return amounts.length === 3 && units.length === 3 && amounts.every((row, i) =>
      Math.abs(row.left - amounts[0].left) < 1 && Math.abs(units[i].right - units[0].right) < 1 &&
      row.right < units[i].left && (!i || row.top > amounts[i - 1].top));
  }), 'quote numbers and TON units align independently');
  assert.equal(await delayed.dialog.locator('#draft-note > *').count(), 1, 'the fee breakdown has no trailing note');
  await waitForSavedName(delayed.page, 'During_quote');
  assert(await isFocused(openWallet), 'quote restores keyboard focus');
  await delayed.page.evaluate(() => { window.holdConfirmation = window.holdDelivery = true; });
  const original = await delayed.page.locator('li[aria-label="Before_TON"]').elementHandle();
  await openWallet.click();
  const confirmed = delayed.page.getByRole('listitem', {name:'During_quote', exact:true});
  await delayed.dialog.locator('#mint-info:not([hidden])').waitFor();
  assert.equal(await confirmed.locator('.drawing-mark').textContent(), 'DRAFT');
  assert.equal(await delayed.dialog.locator('#draft-note').textContent(), '');
  assert(await isFocused(delayed.dialog), 'waiting keeps keyboard navigation inside the draft');
  await delayed.page.evaluate(() => window.deliver());
  const signing = delayed.dialog.getByRole('dialog', {name:'TON signing'});
  await signing.waitFor();
  assert(await isFocused(signing), 'the SDK owns focus during signing');
  assert.equal(await delayed.page.evaluate(() => window.mintSends.length), 1);
  await delayed.page.evaluate(() => window.approveMint());
  await delayed.dialog.getByText('Waiting for confirmation').waitFor();
  assert.equal(await confirmed.locator('.drawing-mark').textContent(), 'MINTING');
  assert(await openWallet.isHidden(), 'submitted requests cannot reopen the wallet');
  assert(await isFocused(delayed.dialog), 'focus returns after the signing dialog closes');
  await delayed.page.keyboard.press('j');
  assert(await isFocused(delayed.dialog.getByRole('button', {name:'Open in Canvas'})));
  await delayed.page.waitForFunction(() => !!window.releaseConfirmation);
  const previewSize = el => [el.clientWidth, el.clientHeight, el.querySelector('svg').clientWidth, el.querySelector('svg').clientHeight];
  const mintSize = await delayed.page.locator('#draft-picture').evaluate(previewSize);
  await delayed.page.evaluate(() => window.releaseConfirmation());
  await delayed.dialog.waitFor({state:'hidden'});
  await delayed.page.locator('#detail-picture[aria-disabled=false]').waitFor();
  assert.deepEqual(await delayed.page.locator('#detail-picture').evaluate(previewSize), mintSize);
  assert(await original.evaluate(el => el.isConnected), 'minting promotes the original card');
  assert.match(await delayed.page.locator('#detail-ton').getAttribute('href'), /testnet\.tonviewer\.com\/test-mint$/);
  await delayed.page.keyboard.press('Escape');
  await confirmed.locator('.drawing-mark[hidden]').waitFor({state:'attached'});
  assert.equal(await confirmed.count(), 1);
  assert.deepEqual(await savedNames(delayed.page), ['During_quote'], 'a verified mint leaves its saved draft intact');

  // Recreate a pre-refactor local copy with no mint metadata.
  const claimId = await delayed.page.evaluate(async url => {
    const { loadDrafts, saveDraft } = await import(url);
    const [record] = await loadDrafts();
    await saveDraft({ ...record, mint: null });
    return window.claimId;
  }, draftStore);
  await delayed.page.addInitScript(id => {
    window.restoreWallet = true;
    window.archiveMint = {id, handle:'During_quote', ownerKey:'second', address:'test-mint'};
  }, claimId);
  async function resumeArchive(page) {
    await page.reload();
    await page.waitForFunction(() => !!window.releaseArchivePage);
    await page.evaluate(() => window.releaseArchivePage());
  }
  await resumeArchive(delayed.page);
  await confirmed.locator('.drawing-mark[hidden]').waitFor({state:'attached'});
  assert.equal(await confirmed.count(), 1, 'legacy local and archive copies share a card');
  await delayed.page.reload();
  await delayed.page.waitForFunction(() => !!window.releaseArchivePage);
  await delayed.page.evaluate(() => {
    window.archiveMint.ownerKey = 'first';
    window.releaseArchivePage();
  });
  await confirmed.waitFor({state:'hidden'});
  await delayed.page.getByRole('button', {name:'Find', exact:true}).click();
  await delayed.page.getByRole('textbox', {name:'Find by name'}).fill('During_quote');
  await confirmed.waitFor();
  assert.deepEqual(await savedNames(delayed.page), ['During_quote']);

  const failed = await openFixtureDraft('Send scaled diamond', slowSender);
  await failed.name.fill('Unverified_mint');
  await waitForSavedName(failed.page, 'Unverified_mint');
  await failed.dialog.getByRole('button', {name:'Connect', exact:true}).click();
  await failed.dialog.getByRole('button', {name:'Choose test wallet'}).click();
  await failed.page.evaluate(() => { window.failBeforeSend = true; });
  await failed.page.waitForFunction(() => typeof window.releaseArchivePage === 'function');
  await failed.page.evaluate(() => window.releaseArchivePage());
  await failed.mint.click();
  await failed.page.waitForFunction(() => typeof window.releaseDraftQuote === 'function');
  await failed.page.evaluate(() => window.releaseDraftQuote());
  await failed.dialog.getByRole('button', {name:'Open wallet', exact:true}).click();
  assert.equal(await failed.page.locator('#mint-status').count(), 0);
  const unverifiedDraft = failed.page.getByRole('listitem', {name:'Unverified_mint', exact:true});
  await failed.mint.waitFor();
  await failed.page.evaluate(() => {
    window.failBeforeSend = false;
    window.declineMint = window.autoQuote = true;
  });
  await failed.mint.click();
  const openAgain = failed.dialog.getByRole('button', {name:'Open wallet', exact:true});
  await openAgain.click();
  await failed.dialog.locator('#draft-note dl').waitFor();
  assert(await isFocused(openAgain), 'decline returns focus to the reviewed bill');
  await failed.page.evaluate(() => {
    window.declineMint = false;
    window.rejectMintSubmission = true;
  });
  await openAgain.click();
  async function expectTracking() {
    await failed.dialog.locator('#mint-info:not([hidden])').waitFor();
    assert.equal(await unverifiedDraft.locator('.drawing-mark').textContent(), 'DRAFT');
    assert.equal(await failed.dialog.locator('#draft-note').textContent(), 'Waiting for confirmation');
    assert(await failed.mint.isHidden() && await openAgain.isHidden());
    assert.equal(await failed.dialog.getByRole('button', {name:/Review|Check again|Submit again/}).count(), 0);
  }
  await expectTracking();
  const reads = await failed.page.evaluate(() => window.claimReads);
  await failed.page.waitForFunction(count => window.claimReads > count, reads);
  assert.equal(await failed.page.evaluate(() => window.mintSends.length), 1, 'tracking never resends');
  assert((await savedNames(failed.page)).includes('Unverified_mint'), 'the failure preserves the saved draft');
  await failed.page.waitForFunction(async url =>
    (await (await import(url)).loadDrafts()).some(record => record.mint?.state === 'PENDING'), draftStore);
  async function expireRequest() {
    const expiry = await failed.page.evaluate(() => window.mintSends.at(-1)[2]);
    await failed.page.clock.setFixedTime(new Date((expiry + 1) * 1000));
    await failed.page.keyboard.press('Escape');
    await unverifiedDraft.click();
    await failed.mint.waitFor();
    assert.equal(await failed.dialog.locator('#draft-note').textContent(), '');
  }
  await expireRequest();
  await failed.page.evaluate(() => { window.blockedClaim = true; });
  await failed.mint.click();
  await failed.dialog.getByText('Drawing already claimed').waitFor();
  assert.equal(await failed.page.evaluate(() => window.mintSends.length), 1);
  await failed.page.evaluate(() => { window.blockedClaim = false; });
  await failed.mint.click();
  await openAgain.waitFor();
  assert.equal(await failed.page.evaluate(() => window.mintSends.length), 1, 'review never sends a payment');
  await openAgain.click();
  await failed.page.waitForFunction(() => window.mintSends.length === 2);
  await expectTracking();
  await expireRequest();
  await failed.page.evaluate(() => { window.newPrice = 60_000_000n; });
  await failed.mint.click();
  await failed.dialog.locator('#draft-note dl').getByText('0.26', {exact:true}).waitFor();
  assert.equal(await failed.page.evaluate(() => window.mintSends.length), 2, 'changed price requires review');
  await failed.page.evaluate(() => { window.controller = 'replacement'; });
  await openAgain.click();
  await failed.dialog.locator('#draft-note dl').getByText('0.26', {exact:true}).waitFor();
  assert.equal(await failed.page.evaluate(() => window.mintSends.length), 2, 'changed controller requires review');
  await openAgain.click();
  await failed.page.waitForFunction(() => window.mintSends.length === 3);
  assert.deepEqual(await failed.page.evaluate(() => window.mintSends.map(row => row.slice(0, 2))), [
    ['Unverified_mint','250000000'], ['Unverified_mint','250000000'], ['Unverified_mint','260000000'],
  ]);
  // A pre-upgrade record has no remembered amount or wallet deadline.
  await failed.page.waitForFunction(async url =>
    (await (await import(url)).loadDrafts()).some(record =>
      record.mint?.state === 'PENDING' && record.mint.amount === '260000000'), draftStore);
  const recoveredId = await failed.page.evaluate(async url => {
    const { loadDrafts, saveDraft } = await import(url);
    const record = (await loadDrafts()).find(record => record.handle === 'Unverified_mint');
    await saveDraft({ ...record, mint: { collection: record.mint.collection, state: 'PENDING' } });
    return window.claimId;
  }, draftStore);
  await failed.page.addInitScript(() => { window.restoreWallet = window.autoQuote = true; });
  await resumeArchive(failed.page);
  await unverifiedDraft.click();
  await expectTracking();
  await failed.page.keyboard.press('Escape');
  await failed.page.clock.setFixedTime(new Date(await failed.page.evaluate(() => Date.now() + 301000)));
  await unverifiedDraft.click();
  await failed.mint.click();
  await openAgain.waitFor();
  assert.equal(await failed.page.evaluate(() => window.mintSends), undefined, 'unknown old prices require review');
  await failed.page.addInitScript(id => {
    window.recoverMint = {id, handle:'Unverified_mint', ownerKey:'second', address:'recovered'};
  }, recoveredId);
  await resumeArchive(failed.page);
  await unverifiedDraft.locator('.drawing-mark[hidden]').waitFor({state:'attached'});
  assert.equal(await unverifiedDraft.count(), 1, 'a pending claim resolves after reload without another send');
  await slow.close();

  for (const [outcome,message] of [
    ['name','Name already taken — mint price refunded'],
    ['refunded','Mint failed — mint price refunded'],
    ['drawing','Drawing already minted — mint price refunded'],
  ]) {
    const device = await openContext({viewport:{width:320,height:680}}, {holdDraftChecks:true});
    const page = await device.newPage();
    await page.addInitScript(state=>{
      window.restoreWallet=true;
      window.historyCase=state;
    },outcome);
    await page.goto(gallery);
    const card = page.getByRole('listitem',{name:'Recovered',exact:true});
    await card.waitFor();
    assert.equal(await card.locator('.drawing-mark').textContent(),'MINTING');
    await card.click();
    await page.locator('#draft-picture svg path').first().waitFor({state:'attached'});
    await page.waitForFunction(()=>!!window.releaseOutcome);
    if (outcome==='name') {
      assert(await page.evaluate(()=>window.outageSeen));
      assert.equal(await card.locator('.drawing-mark').textContent(),'MINTING');
    }
    await page.evaluate(()=>window.releaseOutcome());
    const notice = page.getByText(message,{exact:true});
    await notice.waitFor();
    assert(await notice.evaluate(el=>el.getClientRects().length===1 && el.parentElement.scrollWidth<=el.parentElement.clientWidth));
    if (outcome==='drawing') {
      await page.locator('#drawing-detail[open]').waitFor();
      assert.match(await page.locator('#detail-ton').getAttribute('href'),/other-wallet-nft$/);
      assert.equal(await page.locator('li[aria-label="Winner"] .drawing-mark').textContent(),'');
    } else {
      assert.equal(await card.locator('.drawing-mark').textContent(),'DRAFT');
      assert(await page.locator('#draft-name-input').isEnabled());
      assert.equal(await page.locator('#draft-name-input').inputValue(),'Recovered');
    }
    assert.equal(await page.evaluate(()=>window.mintSends),undefined);
    await device.close();
  }

  // A drawing minted from another browser opens that mint instead of a mint editor.
  const elsewhere = await openContext();
  await elsewhere.addInitScript(() => { window.claimedDrawing = true; });
  const elsewhereSender = await elsewhere.newPage();
  await elsewhereSender.goto(desktop + '/large-drawing-test');
  const [taken] = await Promise.all([
    elsewhereSender.waitForEvent('popup'), elsewhereSender.getByRole('button', { name: 'Send diamond', exact: true }).click(),
  ]);
  await taken.locator('#drawing-detail[open]').waitFor();
  assert.equal(await taken.locator('#reveal-name').textContent(), 'Taken_diamond');
  assert.match(await taken.locator('#detail-ton').getAttribute('href'), /testnet\.tonviewer\.com\/other-wallet-nft$/);
  await taken.locator('#detail-picture[aria-disabled=false]').waitFor();
  assert.equal(await taken.evaluate(() => window.claimReads), 1, 'the handoff reads the claim once');
  assert.equal(await taken.getByRole('dialog', { name: 'Drawing draft' }).count(), 0, 'a claimed drawing opens no editor');
  assert.deepEqual(await savedNames(taken), [], 'a claimed drawing saves no draft');
  await taken.keyboard.press('Escape');
  await taken.locator('#drawing-detail').waitFor({ state: 'hidden' });
  const takenCard = taken.getByRole('listitem', { name: 'Taken_diamond', exact: true });
  assert(await takenCard.isHidden(), "another wallet's drawing stays out of My");
  await taken.getByRole('button', { name: 'Find', exact: true }).click();
  await taken.getByRole('textbox', { name: 'Find by name' }).fill('taken');
  await takenCard.waitFor();
  await takenCard.click();
  await taken.locator('#drawing-detail[open]').waitFor();
  await taken.close();
  await elsewhere.close();

  // An unreadable claim or an unavailable backend leaves the draft flow unchanged.
  const outage = await openContext();
  await outage.addInitScript(() => { window.failClaimRead = true; });
  const outageSender = await outage.newPage();
  await outageSender.goto(desktop + '/large-drawing-test');
  const { page: unreadable, name: unreadableName } = await openFixtureDraft('Send diamond', outageSender);
  await unreadableName.waitFor();
  assert.equal(await unreadable.evaluate(() => window.claimReads), 1, 'an unreadable claim still opens the editor');
  await unreadable.close();
  await outage.close();
  const broken = await openContext({}, { failedModule: true });
  const brokenSender = await broken.newPage();
  await brokenSender.goto(desktop + '/large-drawing-test');
  const { page: unconfigured, name: unconfiguredName } = await openFixtureDraft('Send diamond', brokenSender);
  await unconfiguredName.waitFor();
  assert.equal(await unconfigured.locator('#shelf-status').textContent(), 'Could not load drawings — reload page');
  assert.equal(await unconfigured.evaluate(() => window.claimReads), undefined, 'no reader, no claim read');
  await unconfigured.close();
  await broken.close();
  console.log('Drawing handoff, same-tab wallet switching, preview sizing, responsive drafts and mint limits passed.');
} finally {
  await browser.close();
}
