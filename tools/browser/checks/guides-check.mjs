import assert from 'node:assert/strict';
import { chromium, firefox, webkit } from 'playwright';
import { assetManifest } from '../lib/build-identity.mjs';
import { installProbe } from '../lib/browser-probe.mjs';
import { resolveCheckBrowsers } from '../lib/check-browsers.mjs';

const base = new URL('/', process.env.VIMMER_URL || 'http://127.0.0.1:8000');
const manifest = await assetManifest(base);
const previewRenderer = manifest['vimmer-preview-renderer.mjs'] || '/vimmer-preview-renderer.mjs';
const previewElement = manifest['vimmer-preview.mjs'] || '/vimmer-preview.mjs';
const { names } = resolveCheckBrowsers(process.argv.slice(2), '1', []);

async function checkPlaybackOptions(browser) {
  const page = await browser.newPage({ reducedMotion: 'no-preference' });
  try {
    await page.addInitScript(() => {
      let id = 0;
      const pending = new Map();
      window.requestAnimationFrame = callback => {
        pending.set(++id, callback);
        return id;
      };
      window.cancelAnimationFrame = id => pending.delete(id);
      window.previewClock = {
        get pending() {
          return pending.size;
        },
        tick(now) {
          const callbacks = [...pending.values()];
          pending.clear();
          for (const callback of callbacks) callback(now);
        },
      };
    });
    const url = new URL('/preview-options-test', base);
    await page.route(url.href, route =>
      route.fulfill({
        contentType: 'text/html',
        body: `
      <!doctype html>
      <script type="module" src="${previewElement}"></script>
      <vimmer-preview script="kl'h" duration="20000" hide-pen></vimmer-preview>
    `,
      }),
    );
    await page.goto(url.href);
    await page.waitForFunction(() => window.previewClock.pending > 0, null, { polling: 30 });
    const playback = await page.evaluate(async rendererUrl => {
      const { createVmsPreview } = await import(rendererUrl);
      const preview = document.querySelector('vimmer-preview');
      const canvas = preview.shadowRoot.querySelector('canvas');
      const reference = document.createElement('canvas');
      reference.width = canvas.width;
      reference.height = canvas.height;
      const picture = await createVmsPreview(reference, preview.getAttribute('script'));
      const matches = (time, pen) => {
        picture.render(time, pen);
        return canvas.toDataURL() === reference.toDataURL();
      };
      const clock = window.previewClock;
      clock.tick(0);
      clock.tick(10000);
      const halfway = matches(picture.duration / 2, false);
      const hiddenPen = !matches(picture.duration / 2, true);
      clock.tick(20500);
      const held = matches(Infinity, false);
      clock.tick(21000);
      const looped = matches(0, false);
      preview.removeAttribute('hide-pen');
      preview.setAttribute('duration', 'invalid');
      clock.tick(22000);
      clock.tick(22000 + picture.duration / 2);
      const defaults = matches(picture.duration / 2, true);
      preview.setAttribute('static', '');
      const still = matches(Infinity, false) && clock.pending === 0;
      return { halfway, hiddenPen, held, looped, defaults, still };
    }, previewRenderer);
    assert.deepEqual(playback, {
      halfway: true,
      hiddenPen: true,
      held: true,
      looped: true,
      defaults: true,
      still: true,
    });

    // Drive the real tour with the same frame clock, without waiting through each cycle.
    await page.goto(new URL('/tour', base).href);
    await page.waitForFunction(() => window.previewClock.pending > 0, null, { polling: 30 });
    const hold = await page.evaluate(() => {
      const canvas = document.querySelector('vimmer-preview').shadowRoot.querySelector('canvas');
      const snapshot = ms => {
        window.previewClock.tick(ms);
        return canvas.toDataURL();
      };
      const start = snapshot(0);
      const end = snapshot(1300);
      return start !== end && snapshot(2799) === end && snapshot(2800) === start;
    });
    assert(hold, 'the first preview holds for 1500 ms before restarting');
    const cards = page.locator('.guide');
    const timings = await cards.evaluateAll(async (cards, rendererUrl) => {
      const { createVmsPreview, createVmsPractice } = await import(rendererUrl);
      const canvas = document.createElement('canvas');
      const timings = [];
      for (const card of cards) {
        const source = card.querySelector('.guide-script').textContent;
        const preview = await createVmsPreview(canvas, source);
        const practice = await createVmsPractice(canvas, source.replaceAll(' ', ''));
        if (practice.duration !== preview.duration) throw new Error(`Duration mismatch: ${source}`);
        for (const fraction of [0.1, 0.45, 0.8]) {
          const ms = preview.duration * fraction;
          preview.render(ms, true);
          const frame = canvas.toDataURL();
          practice.render(ms, true);
          if (canvas.toDataURL() !== frame) throw new Error(`Frame mismatch: ${source} at ${ms} ms`);
        }
        timings.push(preview.duration);
      }
      return timings;
    }, previewRenderer);
    let now = 3000;
    const advance = async ms => {
      await page.evaluate(
        ([start, end]) => {
          window.previewClock.tick(start);
          window.previewClock.tick(end);
        },
        [now, now + ms],
      );
      now += ms;
    };
    // Rapid input preserves preview timing. Undo releases one side of the square or the entire cycle.
    for (const [card, fullMs, retryMs] of [
      [cards.first(), timings[0], timings[0] / 4],
      [cards.last(), timings.at(-1), timings.at(-1)],
    ]) {
      await card.locator('.guide-try').evaluate(button => button.click());
      await page.waitForFunction(
        canvas => canvas.getContext('2d').getImageData(0, 0, canvas.width, canvas.height).data.some(Boolean),
        await card.locator('.guide-practice-canvas').elementHandle(),
        { polling: 30 },
      );
      const keys = (await card.locator('.guide-script').textContent()).replaceAll(' ', '');
      const status = card.getByRole('status');
      await page.keyboard.type(keys);
      await advance(fullMs - 1);
      assert.equal(await status.textContent(), 'Drawing…');
      await page.keyboard.press('Backspace');
      assert.match(await status.textContent(), /^Step /);
      await page.keyboard.press(keys.at(-1));
      await advance(retryMs - 1);
      assert.equal(await status.textContent(), 'Drawing…');
      await advance(2);
      assert.equal(await status.textContent(), 'Lesson complete.');
      await page.keyboard.press('Escape');
    }
  } finally {
    await page.close();
  }
}

async function checkCanvasLoading(browser) {
  const page = await browser.newPage();
  let release;
  const holdWasm = new Promise(resolve => {
    release = resolve;
  });
  const wasm = new URL(manifest['vimmer_bg.wasm'], base).href;
  try {
    await page.addInitScript(installProbe);
    await page.route(wasm, async route => {
      await holdWasm;
      await route.continue();
    });
    await page.goto(new URL('/canvas', base).href, { waitUntil: 'commit' });
    const backdrop = page.locator('#canvas-loading');
    await backdrop.waitFor();
    assert.match(await backdrop.evaluate(element => getComputedStyle(element).backgroundImage), /linear-gradient/);
    const label = backdrop.getByRole('status');
    await label.waitFor();
    assert.equal(await label.textContent(), 'Loading…');
    assert.equal(await label.evaluate(element => getComputedStyle(element).animationDelay), '0.2s');
    assert.equal(
      await page.evaluate(() => window.__vimmerProbe.firstDrawMs),
      null,
      'the backdrop is visible while Wasm is held',
    );
    release();
    await backdrop.waitFor({ state: 'detached', timeout: 30000 });
    assert.notEqual(
      await page.evaluate(() => window.__vimmerProbe.firstDrawMs),
      null,
      'Canvas draws before removing the backdrop',
    );

    const canvas = page.locator('#vimmer');
    await canvas.focus();
    await page.waitForFunction(async () => {
      const { canvas_key_scope } = await import(document.querySelector('#vimmer').dataset.module);
      return (canvas_key_scope() & 16) !== 0;
    });
    await page.keyboard.press('j', { delay: 80 });
    await page.waitForTimeout(300);
    await page.keyboard.press('e');
    const card = page.getByRole('dialog', { name: 'Your Drawing' });
    const preview = card.getByRole('img', { name: 'Preview of the entire drawing' });
    await preview.waitFor();
    assert(
      await preview.evaluate(svg => {
        const { width, height } = svg.viewBox.baseVal;
        return height > width && svg.querySelector('path').getTotalLength() > 0;
      }),
      'a single j move is shown as a vertical stroke in the export preview',
    );
    const size = card.getByRole('note', { name: 'Drawing size: 1 by 2 Vimmer cells' });
    assert.equal(await size.textContent(), '1 × 2');
    assert(
      await size.evaluate(label => {
        const style = getComputedStyle(label);
        return (
          style.backgroundColor === getComputedStyle(label.parentElement).backgroundColor &&
          parseFloat(style.paddingInlineStart) > 0
        );
      }),
      'the Canvas size label uses the preview color with a small inset around the text',
    );
    await page.keyboard.press('Escape');
    await card.waitFor({ state: 'hidden' });
    await page.locator('#drawing-preview svg').waitFor({ state: 'detached' });
    await page.keyboard.press('Escape');
    await page.waitForURL(base.href);
    assert.equal(await page.locator('.actions .button').getAttribute('href'), '/canvas');

    await page.unroute(wasm);
    await page.route(wasm, route => route.abort('failed'));
    await page.goto(new URL('/canvas', base).href, { waitUntil: 'commit' });
    await page.getByRole('alert').waitFor();
    assert.equal(await backdrop.count(), 0, 'a startup error replaces the backdrop');
  } finally {
    release();
    await page.close();
  }
}

async function checkStartupPrompt(browser) {
  const context = await browser.newContext({ viewport: { width: 960, height: 640 }, deviceScaleFactor: 1 });
  const tour = await context.newPage();
  try {
    await context.addInitScript(() => {
      // Make autoplay suspension deterministic without changing the shipped input path.
      const audio = (window.AudioContext ?? window.webkitAudioContext).prototype;
      Object.defineProperty(audio, 'state', { get: () => (window.audioReleased ? 'running' : 'suspended') });
      audio.resume = function () {
        if (window.allowAudioRelease && !window.audioReleased) {
          window.audioReleased = true;
          this.dispatchEvent(new Event('statechange'));
        }
        return Promise.resolve();
      };
    });
    await tour.goto(new URL('/tour', base).href);
    const [page] = await Promise.all([tour.waitForEvent('popup'), tour.locator('.guide-play').first().click()]);
    const hint = page.locator('#sound-hint');
    await hint.waitFor();
    await page.locator('#canvas-loading').waitFor({ state: 'detached', timeout: 90000 });
    async function footerPaperPixels() {
      const image = await page.screenshot({
        // Look behind the prompt without clearing the audio gate.
        style: '#sound-hint { visibility: hidden !important }',
        clip: { x: 0, y: 465, width: 960, height: 175 },
      });
      return page.evaluate(async base64 => {
        const img = new Image();
        img.src = `data:image/png;base64,${base64}`;
        await img.decode();
        const canvas = document.createElement('canvas');
        canvas.width = img.naturalWidth;
        canvas.height = img.naturalHeight;
        const ctx = canvas.getContext('2d');
        ctx.drawImage(img, 0, 0);
        const { data } = ctx.getImageData(0, 0, canvas.width, canvas.height);
        const paper = [230, 232, 225]; // HUD paper, src/hud.rs
        let count = 0;
        for (let i = 0; i < data.length; i += 4) {
          if (paper.every((channel, j) => Math.abs(channel - data[i + j]) <= 1)) count++;
        }
        return count;
      }, image.toString('base64'));
    }
    assert((await footerPaperPixels()) < 40, 'the control panels are not painted behind the startup prompt');
    await page.evaluate(() => {
      window.allowAudioRelease = true;
    });
    await page.keyboard.press('Enter');
    await hint.waitFor({ state: 'hidden' });
    await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
    assert((await footerPaperPixels()) > 1000, 'the control panels return after the startup prompt');
  } finally {
    await context.close();
  }
}

for (const name of names) {
  const engine = { chrome: chromium, firefox, webkit }[name];
  const browser = await engine.launch({ headless: true, ...(name === 'chrome' ? { channel: 'chrome' } : {}) });
  try {
    const context = await browser.newContext({ viewport: { width: 960, height: 640 } });
    const page = await context.newPage();
    // macOS WebKit's default links-and-controls traversal uses Option+Tab.
    const tab = name === 'webkit' ? 'Alt+Tab' : 'Tab';
    const errors = [];
    const requests = new Set();
    const watchErrors = tab => tab.on('pageerror', error => errors.push(error.message));
    watchErrors(page);
    context.on('page', watchErrors);
    context.on('request', request =>
      requests.add(new URL(request.url()).pathname.replace(/^\/_immutable\/[a-f0-9]{32}/, '')),
    );
    await context.addInitScript(installProbe);
    await page.goto(base.href);
    assert.equal(await page.locator('h1').textContent(), 'Vimmer');
    const introStyles = control =>
      page.locator('.page-intro').evaluate(async (intro, selector) => {
        await document.fonts.ready;
        const [label, title, copy] = intro.children;
        const top = element => element.getBoundingClientRect().top;
        const bottom = element => element.getBoundingClientRect().bottom;
        return {
          top: top(label),
          labelGap: top(title) - bottom(label),
          copyGap: top(copy) - bottom(title),
          fontSizes: [label, title, copy, document.querySelector(selector)].map(
            element => getComputedStyle(element).fontSize,
          ),
        };
      }, control);
    const homeIntro = await introStyles('.actions a');
    const actionColors = locator =>
      locator.evaluate(element => {
        const { backgroundColor, color } = getComputedStyle(element);
        return { backgroundColor, color };
      });
    const homeActionColors = await actionColors(page.locator('.actions .button'));
    const headingStyles = locator =>
      locator.evaluateAll(headings =>
        headings.map(heading => {
          const { fontFamily, fontWeight, letterSpacing, fontSize } = getComputedStyle(heading);
          return { fontFamily, fontWeight, letterSpacing, fontSize };
        }),
      );
    const [wordmark] = await headingStyles(page.locator('h1'));
    assert.match(wordmark.fontFamily, /^["']?Fira Mono\b/);
    assert.equal(wordmark.fontWeight, '500');
    assert(['normal', '0px'].includes(wordmark.letterSpacing));
    assert.deepEqual(
      await page.locator('.page-intro > h1 + p').evaluate(element => {
        const { fontFamily, fontWeight } = getComputedStyle(element);
        return [fontFamily.replace(/["']/g, ''), fontWeight];
      }),
      ['Fira Mono', '400'],
    );
    for (const weight of ['400', '500']) {
      assert(
        await page.evaluate(async weight => {
          const fonts = await document.fonts.load(`${weight} 32px "Fira Mono"`);
          return fonts.some(font => font.weight === weight && font.status === 'loaded');
        }, weight),
        `The bundled Fira Mono ${weight} face did not load`,
      );
    }
    assert.deepEqual(await page.locator('nav a').evaluateAll(links => links.map(link => link.getAttribute('href'))), [
      '/canvas',
      '/tour',
      '/gallery',
    ]);
    assert.equal(await page.getByText('A live canvas', { exact: false }).count(), 0);
    assert(await page.getByText('A drawing can start', { exact: false }).isVisible());
    assert.equal(await page.locator('vimmer-preview').count(), 0);
    const gameAssets = ['/vimmer.js', '/vimmer_bg.wasm'];
    const previewAssets = [
      '/vimmer-preview.mjs',
      '/vimmer-preview-renderer.mjs',
      '/vimmer_preview_engine.js',
      '/vimmer_preview_engine_bg.wasm',
    ];
    for (const asset of [...gameAssets, ...previewAssets, '/tour/lesson.mjs', '/gallery/ton-live.mjs']) {
      assert(!requests.has(asset), `Landing page loaded ${asset}`);
    }

    const selected = async name => {
      const link = page.getByRole('link', { name, exact: true });
      assert(await link.locator('.selection-arrow').isVisible());
      assert.equal(await page.locator('.selection-arrow:visible').count(), 1);
      assert.equal(await link.getAttribute('class'), 'button');
    };
    await selected('Canvas');
    const tourLink = page.getByRole('link', { name: 'Interactive tour', exact: true });
    assert(
      await tourLink.evaluate(link => {
        const { paddingInlineStart, paddingInlineEnd } = getComputedStyle(link);
        return (
          paddingInlineStart === '0px' &&
          paddingInlineEnd === '0px' &&
          getComputedStyle(link.querySelector('.selection-arrow')).display === 'none'
        );
      }),
      'unselected home links reserve no button padding or arrow space',
    );
    const tourBox = await tourLink.boundingBox();
    const pointer = [tourBox.x + tourBox.width / 2, tourBox.y + tourBox.height / 2];
    await page.mouse.move(...pointer);
    await selected('Interactive tour');
    await page.keyboard.press('h');
    await selected('Canvas');
    await page.mouse.move(...pointer);
    await selected('Canvas'); // No movement: the keyboard retains control.
    await page.keyboard.press('l');
    await selected('Interactive tour');
    await page.keyboard.press('l');
    await selected('Gallery');
    await page.keyboard.press('Enter');
    await page.waitForURL(new URL('/gallery', base).href);
    assert.equal(await page.title(), 'Gallery — Vimmer');
    await page.goBack();
    await page.waitForURL(base.href);
    await page.getByRole('link', { name: 'Gallery', exact: true }).focus();
    await selected('Gallery');
    requests.clear();
    await page.keyboard.press('h');
    await selected('Interactive tour');
    await page.keyboard.press('Enter');
    await page.waitForURL(new URL('/tour', base).href);
    assert.equal(new URL(page.url()).pathname, '/tour');
    assert.equal(await page.locator('h1').textContent(), 'Interactive tour');
    assert.equal(await page.title(), 'Tour — Vimmer');
    await page.locator('.guide-try').first().waitFor();
    assert.deepEqual(await introStyles('.guide-try'), homeIntro);
    const cards = page.locator('.guide');
    const lessonFonts = await cards
      .first()
      .locator('.guide-script, .guide-play')
      .evaluateAll(elements => elements.map(element => getComputedStyle(element).fontFamily.replace(/["']/g, '')));
    assert.deepEqual(lessonFonts, ['Fira Mono', 'Fira Mono']);
    const expectGuideAction = async (index, name) => {
      const actions = cards.nth(index).locator('.guide-actions');
      const highlight = actions.locator('.is-selected');
      assert.equal(await highlight.count(), 1);
      assert.equal(await highlight.textContent(), name);
      assert.deepEqual(await actionColors(highlight), homeActionColors);
      const decoration = locator => locator.evaluate(element => getComputedStyle(element).textDecorationLine);
      assert.equal(await decoration(highlight), 'none');
      assert.equal(await decoration(actions.locator(':is(button, a):not(.is-selected)')), 'underline');
    };
    assert.deepEqual(await headingStyles(page.locator('h1')), [wordmark]);
    const withoutSize = ({ fontFamily, fontWeight, letterSpacing }) => ({ fontFamily, fontWeight, letterSpacing });
    assert.deepEqual(
      (await headingStyles(page.locator('.guide h2'))).map(withoutSize),
      Array(11).fill(withoutSize(wordmark)),
    );
    const links = await cards.evaluateAll(links =>
      links.map(link => ({
        script: link.querySelector('.guide-script').textContent,
        href: link.querySelector('a.guide-play').getAttribute('href'),
      })),
    );
    assert.equal(links.length, 11);
    const expectDefaultActions = async () => {
      await page.locator('.guide-try.is-selected').last().waitFor();
      assert.deepEqual(
        await page.locator('.guide-actions .is-selected').allTextContents(),
        Array(links.length).fill('Try the keys'),
      );
    };
    await expectDefaultActions();
    assert(
      await page.evaluate(() => document.activeElement === document.body && scrollY === 0),
      'default actions do not move focus or scroll',
    );
    assert.equal(await page.locator('.guide-shortcuts').count(), 0);
    await page.keyboard.press('l');
    await expectGuideAction(0, 'Play on canvas →');
    assert.equal(
      await page.locator('.guide-try.is-selected').count(),
      links.length - 1,
      'switching one lesson leaves the other defaults intact',
    );
    const secondPlay = cards.nth(1).locator('.guide-play');
    await secondPlay.hover();
    await expectGuideAction(1, 'Play on canvas →');
    assert(await secondPlay.evaluate(link => link === document.activeElement));
    await page.keyboard.press('k');
    assert(
      await cards
        .first()
        .locator('h2')
        .evaluate(title => title === document.activeElement),
      'keyboard navigation continues from the hovered lesson',
    );
    await page.reload();
    await expectDefaultActions();
    assert(links.every(({ script, href }, i) => script && href === `/canvas?from=lesson-${i + 1}`));
    assert(!requests.has('/drawing-handoff.mjs'), 'Tour links need no drawing handoff');

    const first = cards.first();
    const geometry = () =>
      cards.evaluateAll(cards => {
        const stage = cards[0].querySelector('.guide-stage').getBoundingClientRect();
        const copy = cards[0].querySelector('.guide-copy').getBoundingClientRect();
        return {
          previewWidth: stage.width,
          stageBottom: stage.bottom,
          copyTop: copy.top,
          copyLeft: copy.left,
          stageRight: stage.right,
          firstBottom: cards[0].getBoundingClientRect().bottom,
          secondTop: cards[1].getBoundingClientRect().top,
          fits: document.documentElement.scrollWidth <= innerWidth,
        };
      });
    const wide = await geometry();
    assert(
      wide.previewWidth > 440 && wide.copyLeft > wide.stageRight && wide.secondTop + 0.5 >= wide.firstBottom,
      `Expected large, side-by-side content in separate rows: ${JSON.stringify(wide)}`,
    );
    await page.setViewportSize({ width: 390, height: 700 });
    const narrow = await geometry();
    assert(
      narrow.stageBottom <= narrow.copyTop && narrow.secondTop + 0.5 >= narrow.firstBottom && narrow.fits,
      `Expected stacked content without horizontal overflow: ${JSON.stringify(narrow)}`,
    );
    await page.setViewportSize({ width: 960, height: 640 });

    await first.scrollIntoViewIfNeeded();
    const preview = first.locator('vimmer-preview canvas');
    const hasInk = canvas => canvas.getContext('2d').getImageData(0, 0, canvas.width, canvas.height).data.some(Boolean);
    await page.waitForFunction(hasInk, await preview.elementHandle(), { timeout: 30000 });
    assert.equal(await page.locator('vimmer-preview .drawing-size').count(), 0, 'lesson previews show no dimensions');
    const initial = await preview.evaluate(canvas => canvas.toDataURL());
    await page.waitForFunction(
      ([canvas, before]) => canvas.toDataURL() !== before,
      [await preview.elementHandle(), initial],
    );
    const finished = await preview.evaluate(
      async (canvas, { script, rendererUrl }) => {
        const { compileVmsToVma, createVmaPreview, createVmsPreview } = await import(rendererUrl);
        const reference = document.createElement('canvas');
        reference.width = canvas.width;
        reference.height = canvas.height;
        const animated = await createVmsPreview(reference, script);
        animated.render();
        const image = reference.toDataURL();
        // Reverse a cycle (draw only its endpoints) and finish with a normal stroke.
        const travel = "'glkgj";
        const ordered = await createVmsPreview(reference, travel);
        const still = await createVmaPreview(reference, await compileVmsToVma(travel));
        return { image, ordered: ordered.inkSize, still: still.inkSize };
      },
      { script: links[0].script, rendererUrl: previewRenderer },
    );
    assert.notEqual(finished.image, initial);
    assert.deepEqual(
      finished.ordered,
      finished.still,
      'the animated preview and the compiled drawing measure the same ink',
    );
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await page.waitForFunction(
      ([canvas, image]) => canvas.toDataURL() === image,
      [await preview.elementHandle(), finished.image],
    );

    // Practice accepts keys only, keeps wrong keys out, and undoes accepted input one key at a time.
    const firstTry = first.getByRole('button', { name: 'Try the keys' });
    await firstTry.waitFor();
    await page.keyboard.press(tab);
    assert.equal(await firstTry.evaluate(button => button === document.activeElement), true);
    await page.keyboard.press('l');
    assert.equal(await page.locator(':focus').textContent(), 'Play on canvas →');
    await expectGuideAction(0, 'Play on canvas →');
    assert.notDeepEqual(await actionColors(firstTry), homeActionColors, 'only the selected action has the fill');
    await page.keyboard.press('h');
    assert.equal(await page.locator(':focus').textContent(), 'Try the keys');
    await expectGuideAction(0, 'Try the keys');
    assert(await first.locator('.practice').isHidden(), 'h focuses the practice action without opening it');
    await page.keyboard.press('Enter');
    const practice = first.getByRole('region', { name: 'First steps practice' });
    assert.equal(await practice.evaluate(panel => panel === document.activeElement), true);
    await secondPlay.dispatchEvent('pointermove', { pointerType: 'mouse', clientX: 10, clientY: 10 });
    assert(await practice.evaluate(panel => panel === document.activeElement), 'hover cannot take practice focus');
    const practiceCanvas = first.locator('.guide-practice-canvas');
    assert.equal(await practice.getByRole('button').count(), 0);
    assert(await first.locator('.guide-actions').isHidden(), 'the overview actions are hidden during practice');
    await page.waitForFunction(hasInk, await practiceCanvas.elementHandle());
    const starting = await practiceCanvas.evaluate(canvas => canvas.toDataURL());
    await page.keyboard.press('h');
    assert.match(await practice.getByRole('status').textContent(), /^Not quite.*Step 1/);
    assert.equal(await practiceCanvas.evaluate(canvas => canvas.toDataURL()), starting);
    await page.keyboard.press('l');
    assert.match(await practice.getByRole('status').textContent(), /^Step 2/);
    const firstMove = await practiceCanvas.evaluate(canvas => canvas.toDataURL());
    assert.notEqual(firstMove, starting);
    await page.keyboard.type('jhk');
    assert.equal(await practice.getByRole('status').textContent(), 'Lesson complete.');
    await page.keyboard.press('Delete');
    assert.match(await practice.getByRole('status').textContent(), /^Step 4/);
    await page.keyboard.press('Backspace');
    assert.match(await practice.getByRole('status').textContent(), /^Step 3/);
    await page.keyboard.press('Delete');
    assert.match(await practice.getByRole('status').textContent(), /^Step 2/);
    assert.equal(await practiceCanvas.evaluate(canvas => canvas.toDataURL()), firstMove);
    await page.keyboard.press('Delete');
    await page.keyboard.press('Delete');
    assert.match(await practice.getByRole('status').textContent(), /^Step 1/);
    assert.equal(await practiceCanvas.evaluate(canvas => canvas.toDataURL()), starting);
    await page.keyboard.press('l');
    assert.match(await practice.getByRole('status').textContent(), /^Step 2/);
    await page.keyboard.down('Escape');
    assert(await practiceCanvas.isHidden(), 'Escape closes practice');
    assert(await first.locator('.guide-demo').isVisible(), 'Escape restores the lesson preview');
    assert(await first.locator('.guide-actions').isVisible(), 'Escape restores the lesson actions');
    assert(
      await firstTry.evaluate(button => button === document.activeElement),
      'Escape returns focus to the same lesson',
    );
    await expectGuideAction(0, 'Try the keys');
    await page.keyboard.down('Escape');
    await page.keyboard.up('Escape');
    assert.equal(new URL(page.url()).pathname, '/tour', 'holding Escape does not leave the tour');

    // A half-entered group is retained in the sequence, but not drawn.
    const shortcut = cards.nth(3);
    await shortcut.getByRole('button', { name: 'Try the keys' }).click();
    const shortcutCanvas = shortcut.locator('.guide-practice-canvas');
    await page.waitForFunction(hasInk, await shortcutCanvas.elementHandle());
    const beforeGroup = await shortcutCanvas.evaluate(canvas => canvas.toDataURL());
    await page.keyboard.type(';akl;');
    assert.notEqual(await shortcutCanvas.evaluate(canvas => canvas.toDataURL()), beforeGroup);
    await page.keyboard.press('Backspace');
    assert.match(await shortcut.getByRole('status').textContent(), /semicolon/);
    assert.equal(await shortcutCanvas.evaluate(canvas => canvas.toDataURL()), beforeGroup);
    await page.evaluate(() => document.activeElement.blur());
    await page.keyboard.press('Escape');
    assert(await shortcutCanvas.isHidden(), 'Escape also closes practice after focus moves off the panel');

    // Undoing the final g returns to the state before the outer cycle played.
    const nested = cards.last();
    await nested.getByRole('button', { name: 'Try the keys' }).click();
    const nestedCanvas = nested.locator('.guide-practice-canvas');
    await page.waitForFunction(hasInk, await nestedCanvas.elementHandle());
    const recording = await nestedCanvas.evaluate(canvas => canvas.toDataURL());
    const sequence = links.at(-1).script.replaceAll(' ', '');
    await page.keyboard.type(sequence.slice(0, -1));
    assert.equal(
      await nestedCanvas.evaluate(canvas => canvas.toDataURL()),
      recording,
      'Inner closes do not release the outer cycle',
    );
    await page.keyboard.press('g');
    assert.equal(await nested.getByRole('status').textContent(), 'Lesson complete.');
    await page.waitForFunction(
      ([canvas, image]) => canvas.toDataURL() !== image,
      [await nestedCanvas.elementHandle(), recording],
    );
    await page.keyboard.press('Delete');
    assert.match(await nested.getByRole('status').textContent(), /press g/);
    assert.equal(await nestedCanvas.evaluate(canvas => canvas.toDataURL()), recording);
    await page.keyboard.press('g');
    assert.equal(await nested.getByRole('status').textContent(), 'Lesson complete.');
    assert.notEqual(await nestedCanvas.evaluate(canvas => canvas.toDataURL()), recording);
    await page.keyboard.press('Escape');
    assert(await nestedCanvas.isHidden());

    const focusIsLesson = index =>
      cards
        .nth(index)
        .locator('h2')
        .evaluate(heading => heading === document.activeElement);
    await page.evaluate(() => {
      document.activeElement.blur();
      window.scrollTo(0, 0);
    });
    await page.keyboard.press('k');
    assert.equal(await page.evaluate(() => window.scrollY), 0, 'k does not wrap before lesson 1');
    assert(await focusIsLesson(0), 'k selects lesson 1 from the intro');
    await page.keyboard.press('j');
    assert(await focusIsLesson(1), 'j jumps to the next lesson');
    await expectGuideAction(1, 'Try the keys');
    assert(Math.abs((await cards.nth(1).boundingBox()).y) <= 1, 'the next card scrolls to the top');
    await page.keyboard.press('Shift+j');
    assert(await focusIsLesson(1), 'modified keys do not jump');
    await page.keyboard.press('k');
    assert(await focusIsLesson(0), 'k jumps to the previous lesson');
    assert.equal(await page.evaluate(() => window.scrollY), 0, 'returning to lesson 1 shows the tour intro');
    await page.keyboard.press('k');
    assert(await focusIsLesson(0), 'k keeps the first lesson selected at the top');
    assert.equal(await page.evaluate(() => window.scrollY), 0, 'the tour intro stays at the top');

    await cards.nth(3).evaluate(card => card.scrollIntoView());
    await page.keyboard.press('j');
    assert(await focusIsLesson(4), 'navigation follows manual scrolling');
    for (let index = 5; index < links.length - 1; index++) {
      await page.keyboard.press('j');
      assert(await focusIsLesson(index), `j jumps to lesson ${index + 1}`);
    }
    await page.keyboard.press('l');
    await expectGuideAction(links.length - 2, 'Play on canvas →');
    await page.keyboard.press('j');
    assert(await focusIsLesson(links.length - 1), 'j jumps to the last lesson');
    await expectGuideAction(links.length - 1, 'Try the keys');
    await page.keyboard.press('j');
    assert(await focusIsLesson(links.length - 1), 'j does not wrap after the last lesson');
    await page.keyboard.press('l');
    assert(
      await cards
        .last()
        .locator('.guide-play')
        .evaluate(link => link === document.activeElement),
      'l focuses the selected lesson’s Canvas link',
    );
    await page.keyboard.press('k');
    assert(await focusIsLesson(links.length - 2), 'k steps back from the last lesson even when scrolling is clamped');
    await expectGuideAction(links.length - 2, 'Play on canvas →');

    await cards.nth(links.length - 2).evaluate(card => {
      const input = document.createElement('input');
      card.append(input);
      input.focus();
    });
    await page.keyboard.press('j');
    await page.keyboard.press('k');
    const input = cards.nth(links.length - 2).locator('input');
    assert.equal(await input.inputValue(), 'jk', 'editable controls retain letter input');
    await input.evaluate(element => element.remove());

    const fixture = new URL('/preview-fixture.vma', base);
    // One 4-half-cell horizontal stroke: first row at x=0, length delta +4.
    await page.route(fixture.href, route => route.fulfill({ body: Buffer.from([86, 77, 65, 1, 192, 8]) }));
    await page.route(new URL('/preview-fixture.vms', base).href, route => route.fulfill({ body: 'kl' }));
    for (const extension of ['vma', 'vms']) {
      await page.evaluate(extension => {
        const preview = document.createElement('vimmer-preview');
        preview.id = `fixture-${extension}`;
        preview.setAttribute('src', `/preview-fixture.${extension}`);
        document.body.append(preview);
        preview.scrollIntoView();
      }, extension);
      const canvas = page.locator(`#fixture-${extension} canvas`);
      await page.waitForFunction(hasInk, await canvas.elementHandle(), { timeout: 30000 });
    }

    const standalone = await page.evaluate(async rendererUrl => {
      const { createVmsPreview, createVmaPreview, renderVmaPreview, compileVmsToVma } = await import(rendererUrl);
      const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
      const encoded = await compileVmsToVma(';fhk;');
      const offAxis = await renderVmaPreview(svg, encoded);
      const offAxisPath = svg.lastElementChild.getAttribute('d');
      const canvas = document.createElement('canvas');
      const opaqueColor = () => {
        const data = canvas.getContext('2d').getImageData(0, 0, canvas.width, canvas.height).data;
        const alpha = data.findIndex((channel, i) => i % 4 === 3 && channel === 255);
        return alpha < 0 ? [] : Array.from(data.slice(alpha - 3, alpha));
      };
      const source = await createVmsPreview(canvas, 'ljlk');
      source.render();
      const initial = canvas.toDataURL();
      const traceColor = opaqueColor();
      source.render(0, true);
      const penColor = opaqueColor();
      const changed = initial !== canvas.toDataURL();
      (await createVmsPreview(canvas, 'ljlk', { ink: '#123456' })).render(0, true);
      const inheritedColor = opaqueColor();
      (await createVmsPreview(canvas, 'ljlk', { ink: '#123456', pen: '#765432' })).render(0, true);
      const customPen = opaqueColor();
      const drawing = await createVmaPreview(canvas, Uint8Array.of(86, 77, 65, 1, 192, 8));
      const drawingDuration = drawing.duration;
      drawing.render();
      canvas.width = 100;
      drawing.render();
      const ink = canvas.getContext('2d').getImageData(0, 0, canvas.width, canvas.height).data.some(Boolean);
      const centerInkWidth = () => {
        const ctx = canvas.getContext('2d');
        const { data } = ctx.getImageData(canvas.width / 2, 0, 1, canvas.height);
        let width = 0;
        for (let i = 3; i < data.length; i += 4) width += data[i] / 255;
        return width;
      };
      // Compare the sum of pixel coverage, including antialiased edges.
      const longLine = await createVmsPreview(canvas, 'd'.repeat(20) + 'ffl');
      canvas.width = 480;
      canvas.height = 270;
      drawing.render();
      const shortLineWidth = centerInkWidth();
      longLine.render();
      const longLineWidth = centerInkWidth();
      canvas.width = 960;
      canvas.height = 540;
      longLine.render();
      const doubledLineWidth = centerInkWidth();
      // 480 overlapping half-cell scanlines fitted into a 388px-tall ink area.
      const span = 'd'.repeat(20);
      const nextRow = "'gfjg";
      const raster = await createVmsPreview(canvas, `${span}l${nextRow}${span}h${nextRow}`.repeat(240));
      raster.render();
      const { data } = canvas.getContext('2d').getImageData(canvas.width / 2, 100, 1, 340);
      let scanlineAlpha = 255;
      for (let i = 3; i < data.length; i += 4) scanlineAlpha = Math.min(scanlineAlpha, data[i]);
      return {
        sourceDuration: source.duration,
        drawingDuration,
        changed,
        ink,
        encoded: [...encoded],
        offAxis,
        offAxisPath,
        traceColor,
        penColor,
        inheritedColor,
        customPen,
        shortLineWidth,
        longLineWidth,
        doubledLineWidth,
        scanlineAlpha,
      };
    }, previewRenderer);
    assert(standalone.sourceDuration > 0 && standalone.drawingDuration === 0);
    assert(standalone.changed && standalone.ink);
    assert.deepEqual(standalone.encoded, [86, 77, 65, 1, 254, 8, 0, 16, 66, 176]);
    assert.equal(standalone.offAxis.offAxis, true);
    assert.equal(standalone.offAxisPath, 'M0 -2L1 0');
    assert.deepEqual(standalone.traceColor, [66, 73, 64]);
    assert.deepEqual(standalone.penColor, standalone.traceColor);
    assert.deepEqual(standalone.inheritedColor, [18, 52, 86]);
    assert.deepEqual(standalone.customPen, [118, 84, 50]);
    assert(Math.abs(standalone.shortLineWidth - 5) < 0.2, 'Short previews keep their stroke-width cap');
    // The 100-cell line fits into 404px of a 480px canvas with a 0.75-cell pen.
    assert(Math.abs(standalone.longLineWidth - 3.03) < 0.2, 'Long previews use drawing-relative ink');
    assert(Math.abs(standalone.doubledLineWidth - 6.06) < 0.2, 'Ink scales with the backing canvas');
    assert.equal(standalone.scanlineAlpha, 255, 'Overlapping subpixel scanlines leave no light seams');
    assert(requests.has('/vimmer_preview_engine_bg.wasm'));
    for (const asset of gameAssets) {
      assert(!requests.has(asset), `Guides loaded ${asset} while previewing or practising`);
    }
    requests.clear();

    // Activate a guide with an apostrophe and confirm play happened without a paste.
    const guide = cards.nth(7);
    const expected = links[7].script;
    // Start from the lesson's scroll position, not wherever focusing its heading happens to leave it.
    await guide.evaluate(card => card.scrollIntoView({ block: 'start', behavior: 'instant' }));
    await guide.locator('h2').focus();
    await page.keyboard.press('l');
    await page.keyboard.press('j');
    await page.keyboard.press('k');
    assert(await focusIsLesson(7));
    const [canvasPage] = await Promise.all([page.waitForEvent('popup'), page.keyboard.press('Enter')]);
    await canvasPage.waitForURL(new URL('/canvas?from=lesson-8', base).href);
    await canvasPage.waitForFunction(() => window.__vimmerProbe?.firstDrawMs != null, null, { timeout: 90000 });
    await canvasPage.locator('#canvas-loading').waitFor({ state: 'detached' });
    assert(await canvasPage.locator('#error').isHidden());
    await canvasPage.locator('#vimmer').focus();
    const deadline = Date.now() + 15000;
    let state;
    do {
      await canvasPage.keyboard.press('Control+c', { delay: 50 });
      state = await canvasPage.evaluate(() => ({
        copied: window.__vimmerClipboard,
        sinceFirstDraw: performance.now() - window.__vimmerProbe.firstDrawMs,
      }));
      if (state.copied === expected) break;
      await canvasPage.waitForTimeout(60);
    } while (Date.now() < deadline);
    assert.equal(state.copied, expected, 'Autoplay became the last copyable move');
    const delay = 500;
    assert(
      state.sinceFirstDraw >= delay - 30,
      `Autoplay became available after ${state.sinceFirstDraw.toFixed()} ms, expected at least ${delay} ms`,
    );
    for (const asset of gameAssets) assert(requests.has(asset), `Canvas did not load ${asset}`);
    for (const asset of previewAssets) assert(!requests.has(asset), `Canvas loaded ${asset}`);
    const wasm = await canvasPage.evaluateHandle(() => import(document.querySelector('#vimmer').dataset.module));
    const waitForScope = bit =>
      canvasPage.waitForFunction(([wasm, bit]) => (wasm.canvas_key_scope() & bit) !== 0, [wasm, bit]);
    await waitForScope(16);
    for (let i = 0; i < 3; i++) {
      await canvasPage.keyboard.press('=', { delay: 80 });
      await canvasPage.waitForTimeout(120);
    }
    await canvasPage.keyboard.press('=', { delay: 1400 });
    await waitForScope(2);
    await canvasPage.keyboard.press('Escape', { delay: 120 });
    await waitForScope(16);
    assert.equal(new URL(canvasPage.url()).pathname, '/canvas', 'The first Escape closes the full map');
    await Promise.all([
      canvasPage.waitForEvent('close'),
      canvasPage.keyboard.down('Escape').catch(error => {
        if (!canvasPage.isClosed()) throw error;
      }),
    ]);
    await page.bringToFront();
    assert.equal(new URL(page.url()).pathname, '/tour');
    const returnedLink = guide.locator('.guide-play');
    await guide.locator('.guide-play.is-selected').waitFor();
    await expectGuideAction(7, 'Play on canvas →');
    assert(
      await returnedLink.evaluate(link => {
        const { top, bottom } = link.getBoundingClientRect();
        return link === document.activeElement && top >= 0 && bottom <= innerHeight;
      }),
      'Escape focuses the original lesson’s Canvas link in view',
    );
    await page.keyboard.press('j');
    assert(await focusIsLesson(8), 'j continues from the returned lesson');
    await page.keyboard.press('Escape');
    await page.waitForURL(base.href);
    await selected('Interactive tour');
    await page.keyboard.press('Enter');
    await page.waitForURL(new URL('/tour', base).href);
    await firstTry.waitFor();
    await expectGuideAction(0, 'Try the keys');
    await page.keyboard.press('Enter');
    await practice.waitFor();
    await page.keyboard.press('Escape');
    await practice.waitFor({ state: 'hidden' });
    assert.equal(new URL(page.url()).pathname, '/tour');
    await page.keyboard.press('Escape');
    await page.waitForURL(base.href);
    await selected('Interactive tour');
    await page.goto(base.href);
    await selected('Canvas');
    await page.goto(new URL('/tour', base).href);
    // Lesson 8 is itself a recorded cycle: checking it alone cannot distinguish
    // the complete launch source from the last recorded move. Check a plain sequence too.
    const firstCanvas = await context.newPage();
    await firstCanvas.goto(new URL(links[0].href, base).href);
    for (const reload of [false, true]) {
      if (reload) await firstCanvas.reload();
      assert.equal(await firstCanvas.evaluate(() => window.opener), null);
      await firstCanvas.locator('#vimmer').waitFor();
      await firstCanvas.locator('#canvas-loading').waitFor({ state: 'detached', timeout: 90000 });
      if (await firstCanvas.locator('#sound-hint').isVisible()) await firstCanvas.keyboard.press('Enter');
      const firstWasm = await firstCanvas.evaluateHandle(
        () => import(document.querySelector('#vimmer').dataset.module),
      );
      await firstCanvas.waitForFunction(wasm => !(wasm.canvas_key_scope() & 32), firstWasm);
      await firstCanvas.waitForFunction(wasm => !!(wasm.canvas_key_scope() & 32), firstWasm);
      await firstCanvas.keyboard.press('Control+c', { delay: 70 });
      await firstCanvas.waitForFunction(script => window.__vimmerClipboard === script, links[0].script);
    }
    await firstCanvas.keyboard.press('h', { delay: 80 });
    await firstCanvas.keyboard.press('Control+c', { delay: 70 });
    await firstCanvas.waitForFunction(() => window.__vimmerClipboard === 'h');

    await firstCanvas.close();
    await context.close();

    assert.deepEqual(errors, []);
    await checkPlaybackOptions(browser);
    await checkCanvasLoading(browser);
    await checkStartupPrompt(browser);
    console.log(
      `${name}: PASS (guides, preview playback, route-specific Wasm, Canvas loading, autoplay and startup controls)`,
    );
  } finally {
    await browser.close();
  }
}
