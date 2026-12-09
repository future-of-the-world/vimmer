import assert from 'node:assert/strict';
import { chromium, devices } from 'playwright';

const base = new URL(process.env.VIMMER_URL || 'http://127.0.0.1:8000');
const gallery = new URL(process.env.VIMMERS_URL || '/vimmers', base);
gallery.searchParams.set('offers', 'demo');
const browser = await chromium.launch({ channel: 'chrome', headless: true });
try {
  for (const device of [{ viewport: { width: 1440, height: 900 } }, devices['iPhone 13']]) {
    const page = await browser.newPage(device);
    page.setDefaultTimeout(10000);
    await page.goto(gallery.href);
    const profile = page.getByLabel('Mock profile');
    const mine = page.getByRole('button', { name: 'My', exact: true });
    const find = page.getByRole('button', { name: 'Find', exact: true });
    const card = page.locator('#drawings > li[aria-label="vimmy"]');
    const detail = page.getByRole('dialog', { name: 'vimmy', exact: true });
    const requests = detail.locator('#offer-requests');
    const amount = detail.getByLabel('Mock TON amount');
    const send = detail.getByRole('button', { name: 'Send offer' });
    const mark = card.locator('.drawing-mark');
    const close = async () => {
      await page.keyboard.press('Escape');
      await detail.waitFor({ state: 'hidden' });
    };
    async function findVimmy() {
      await find.click();
      await page.getByRole('textbox', { name: 'Find by name' }).fill('vim');
    }
    async function makeOffer(value, invalid = false) {
      await card.click();
      await detail.getByRole('button', { name: 'Offer', exact: true }).click();
      assert(await amount.evaluate(input => input === document.activeElement));
      if (invalid) {
        await amount.fill('0');
        await send.click();
        await detail.getByRole('status').filter({ hasText: 'Enter a positive amount' }).waitFor();
        assert(await requests.isHidden());
      }
      await amount.fill(value);
      await send.click();
      const pending = requests.getByRole('listitem').filter({ hasText: `${value} TON · pending` });
      await pending.getByText('To Vimmy studio', { exact: true }).waitFor();
      assert(await detail.getByRole('button', { name: 'Offer', exact: true }).isHidden(), 'no second pending offer');
      await close();
    }

    await profile.selectOption({ label: 'Diamond studio' });
    assert(await card.isHidden(), 'another profile’s drawing does not start in My');
    await findVimmy();
    await makeOffer('1.25', true);
    await mine.click();
    assert.equal(await mark.innerText(), 'OFFERED');
    await page.reload();
    await profile.selectOption({ label: 'Diamond studio' });
    assert.equal(await mark.innerText(), 'OFFERED', 'the pending request survives reload');
    await card.click();
    await requests.getByRole('button', { name: 'Withdraw', exact: true }).waitFor();
    assert.equal(await requests.getByRole('button', { name: 'Accept', exact: true }).count(), 0);
    await close();

    await profile.selectOption({ label: 'Rooms studio' });
    await findVimmy();
    await makeOffer('2');
    await mine.click();
    await profile.selectOption({ label: 'Vimmy studio' });
    assert.equal(await mark.innerText(), '2 OFFERS');
    await findVimmy();
    assert.equal(await mark.innerText(), 'YOURS');
    await mine.click();
    await card.click();
    const diamond = requests.getByRole('listitem').filter({ hasText: 'From Diamond studio' });
    const rooms = requests.getByRole('listitem').filter({ hasText: 'From Rooms studio' });
    await diamond.getByRole('button', { name: 'Accept', exact: true }).focus();
    await page.keyboard.press('Enter');
    await diamond.getByText('1.25 TON · accepted').waitFor();
    assert.equal(await mark.innerText(), '1 OFFER');
    await rooms.getByRole('button', { name: 'Decline', exact: true }).click();
    await rooms.getByText('2 TON · declined').waitFor();
    assert(await mark.isHidden());
    await close();

    await profile.selectOption({ label: 'Rooms studio' });
    assert(await card.isHidden(), 'resolved outgoing offers no longer pin a drawing in My');
    await findVimmy();
    await card.click();
    await requests.getByText('2 TON · declined').waitFor();
    await close();
    await makeOffer('3');
    await mine.click();
    await card.click();
    await requests.getByRole('button', { name: 'Withdraw', exact: true }).click();
    await requests.getByText('3 TON · withdrawn').waitFor();
    await close();
    assert(await card.isHidden());
    await profile.selectOption({ label: 'Vimmy studio' });
    assert(await card.isVisible(), 'handling a mock offer does not transfer ownership');
    assert(await mark.isHidden(), 'withdrawn offers do not count as incoming');
    await page.context().close();
  }
  console.log('Mock offer sending, persistence, receiving, and actions verified on desktop and phone');
} finally {
  await browser.close();
}
