import assert from 'node:assert/strict';
import { chromium } from 'playwright';

const url = new URL('/collection', process.env.VIMMER_URL || 'http://127.0.0.1:8000');
const browser = await chromium.launch({ channel: 'chrome', headless: true });
try {
  const page = await browser.newPage();
  page.setDefaultTimeout(10000);
  await page.goto(url.href);
  assert.equal(await page.locator('body').getAttribute('data-mode'), 'mock', 'build with VIMMER_TON_MOCK=1');
  const button = page.getByRole('button', { name: 'Connect wallet', exact: true });
  const note = page.locator('#wallet-note');
  const noteAboveButton = () => note.evaluate(element =>
    element.getBoundingClientRect().bottom <= document.getElementById('wallet-button').getBoundingClientRect().top);
  await page.getByText('TON Testnet', { exact: true }).waitFor();
  assert(await button.isEnabled());
  assert(await noteAboveButton(), 'wallet note appears above Connect wallet');
  assert.equal(await note.textContent(), 'No wallet connected.');
  assert.equal(await page.getByText('Select a Testnet account in your wallet before scanning', { exact: false }).count(), 0);

  // Simulate wallet replies at the gallery boundary without a wallet account or live bridge.
  const module = await page.locator('body').getAttribute('data-ton-module');
  await page.route(new URL(module, url).href, route => route.fulfill({
    contentType: 'text/javascript',
    body: `
      export const network = 'testnet';
      export async function createWallet(account, fail) {
        account(null);
        return {
          open() {
            if (window.walletError) fail({ name: window.walletError });
            else account({ key: 'example', address: '0QBj01234567890lLoi', network });
          },
          disconnect() { account(null); },
        };
      }
    `,
  }));
  await page.reload();
  for (const [name, text] of [
    ['WalletWrongNetworkError', /^Wrong network\. Select a Testnet account/],
    ['UserRejectsError', /^Connection canceled/],
    ['WalletTransportError', /^Could not communicate with the wallet/],
    ['ManifestNotFoundError', /^The wallet could not read Vimmer/],
    ['UnknownError', /^Could not update the wallet connection/],
  ]) {
    await page.evaluate(name => { window.walletError = name; }, name);
    await button.click();
    assert.match(await note.textContent(), text);
  }
  await page.evaluate(() => { delete window.walletError; });
  await button.click();
  assert.equal(await note.textContent(), 'Connected · 0QBj...lLoi');
  assert(await noteAboveButton(), 'wallet note appears above Disconnect wallet');
  await page.getByRole('button', { name: 'Disconnect wallet', exact: true }).click();
  assert.equal(await note.textContent(), 'No wallet connected.');
  assert.equal(await page.locator('#network').textContent(), 'TON Testnet');
  console.log('Testnet wallet layout, shortened address, connection errors, and disconnect verified');
} finally {
  await browser.close();
}
