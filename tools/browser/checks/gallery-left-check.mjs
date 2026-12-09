import assert from 'node:assert/strict';
import { chromium } from 'playwright';

// Six local mints give each shelf two complete rows in an isolated desktop profile.
const browser = await chromium.launch({ channel: 'chrome', headless: true });
try {
  const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  await page.goto(process.env.VIMMERS_URL || 'http://127.0.0.1:8000/vimmers');
  await page.evaluate(async () => {
    const manifest = await (await fetch('/asset-manifest.json')).json();
    const { saveMockMint } = await import(manifest['vimmers/mock-mints.mjs']);
    for (let i = 1; i <= 6; i++) await saveMockMint({ handle: `Rail ${i}`, bytes: new Uint8Array([86,77,65,1,0,0,5]) });
  });
  await page.reload();
  await page.getByRole('listitem', { name: 'Rail 6', exact: true }).waitFor();
  for (const section of ['My', 'Find']) {
    const rail = page.getByRole('button', { name: section, exact: true });
    await rail.click();
    const query = page.getByRole('textbox', { name: 'Find by name' });
    if (section === 'Find') await query.fill('rAiL');
    const cards = page.locator('#drawings li:visible');
    const [topLeft, secondLeft, secondMiddle] = await cards.evaluateAll(items => {
      const next = items.findIndex(item => item.offsetTop > items[0].offsetTop);
      if (next < 2 || !items[next + 1]) throw new Error('Expected two rows and two columns');
      return [0, next, next + 1];
    });
    const topMiddle = cards.nth(topLeft + 1);
    await topMiddle.focus();
    await page.keyboard.press('j');
    assert(await cards.nth(secondMiddle).evaluate(card => document.activeElement === card), `${section}: down stays in column`);
    await page.keyboard.press('k');
    assert(await topMiddle.evaluate(card => document.activeElement === card), `${section}: up stays in column`);
    const topRight = cards.nth(secondLeft - 1);
    await topRight.focus();
    await page.keyboard.press('l');
    assert(await topRight.evaluate(card => document.activeElement === card), `${section}: right does not wrap to the next row`);
    await cards.nth(secondMiddle).focus();
    await page.keyboard.press('h');
    assert(await cards.nth(secondLeft).evaluate(card => document.activeElement === card), `${section}: left within row`);
    for (const index of [secondLeft, topLeft]) {
      await cards.nth(index).focus();
      await page.keyboard.press('h');
      assert(await rail.evaluate(button => document.activeElement === button), `${section}: left edge returns to rail`);
      assert.equal(await rail.getAttribute('aria-pressed'), 'true');
    }
    await cards.nth(secondMiddle).focus();
    await page.keyboard.press('Escape');
    assert(await rail.evaluate(button => document.activeElement === button), `${section}: Escape returns to rail from any column`);
    assert.equal(await rail.getAttribute('aria-pressed'), 'true');
    if (section === 'Find') {
      assert.equal(await query.inputValue(), 'rAiL');
      await cards.first().focus();
      await page.keyboard.press('k');
      assert(await query.evaluate(input => document.activeElement === input), 'up still reaches the name field');
    }
  }
  console.log('Verified directional navigation and Escape on My and Find');
} finally { await browser.close(); }
