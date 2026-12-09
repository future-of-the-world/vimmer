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
    const desktop = !device.hasTouch;
    const amount = detail.getByLabel('Mock TON amount');
    const draw = detail.getByRole('button', { name: 'Draw', exact: true });
    const opener = detail.locator('#offer');
    const send = detail.locator('#offer-form button');
    const firstAmount = desktop ? '0,001' : '0.001';
    const secondAmount = desktop ? '0.1' : '0,1';
    const mark = card.locator('.drawing-mark');
    const close = async () => {
      await page.keyboard.press('Escape');
      await detail.waitFor({ state: 'hidden' });
    };
    async function findVimmy() {
      await find.click();
      await page.getByRole('textbox', { name: 'Find by name' }).fill('vim');
    }
    const selected = control => control.evaluate(element =>
      document.activeElement === element && element.classList.contains('is-selected'));
    async function makeOffer(value, invalid = false) {
      const normalized = value.replace(',', '.');
      await card.click();
      const oldOfferBox = await opener.boundingBox();
      const drawBox = await draw.boundingBox();
      await opener.click();
      assert(await amount.evaluate(input => input === document.activeElement));
      if (invalid && desktop) {
        assert(await opener.isHidden(), 'the desktop form replaces the Offer button');
        assert.equal(await send.innerText(), 'Offer');
        assert.equal(await detail.getByRole('button', { name: 'Back', exact: true }).count(), 0);
        const inputBox = await amount.boundingBox(), sendBox = await send.boundingBox();
        assert.deepEqual(await draw.boundingBox(), drawBox, 'Draw stays in place');
        assert(Math.abs(inputBox.x - oldOfferBox.x) < 1 && Math.abs(inputBox.y - oldOfferBox.y) < 1 &&
          sendBox.y === inputBox.y && sendBox.x > inputBox.x && sendBox.width > inputBox.width &&
          Math.abs(sendBox.x + sendBox.width - oldOfferBox.x - oldOfferBox.width) < 1,
          'the larger Offer button and narrower field occupy the original Offer slot');

        assert(await selected(amount));
        assert(await amount.evaluate(input => {
          const field = getComputedStyle(input), draft = getComputedStyle(document.getElementById('draft-name-input'));
          return field.backgroundColor === draft.backgroundColor && field.color === draft.color &&
            field.outlineStyle === 'solid';
        }), 'the selected amount is a light draft-style field with a focus outline');
        await amount.press('Escape');
        assert(await selected(draw) && await amount.isHidden() && await opener.isVisible(),
          'Escape from an empty amount returns to Draw without closing the card');
        await draw.press('l');
        assert(await selected(opener));
        await opener.press('Enter');
        assert(await selected(amount));
        await amount.fill(value);
        await page.keyboard.insertText('.25');
        assert.equal(await amount.inputValue(), value, 'reject a second decimal separator without changing the amount');
        await page.keyboard.down('Escape');
        await page.keyboard.down('Escape');
        await page.keyboard.up('Escape');
        assert(await selected(send) && await requests.isHidden(), 'Escape selects Offer without submitting or closing');
        await send.press('h');
        assert(await selected(amount));
        await amount.press('h');
        assert(await selected(draw));
        await amount.hover();
        assert(await selected(amount));
        await send.hover();
        assert(await selected(send));
        await send.press('h');
        await amount.press('l');
        assert(await selected(send), 'l moves from the amount to Offer');
        await send.press('h');
        await amount.press('Enter');
        assert(await selected(send) && await requests.isHidden(), 'Enter in the amount field selects Offer');
      } else if (invalid) {
        assert(await opener.isVisible(), 'mobile keeps the separate form');
        assert.equal(await send.innerText(), 'Send offer');
      }
      if (invalid) {
        assert.equal(await amount.getAttribute('inputmode'), 'decimal');
        await amount.fill('');
        await page.keyboard.insertText('-0.1');
        assert.equal(await amount.inputValue(), '', 'negative input is rejected rather than turned positive');
        await amount.fill('0,000000001');
        await page.keyboard.insertText('5');
        assert.equal(await amount.inputValue(), '0,000000001', 'the tenth decimal digit is rejected');
        await amount.fill('0,000');
        await send.click();
        await detail.getByRole('status').filter({ hasText: 'Enter a positive amount' }).waitFor();
        assert(await requests.isHidden());
      }
      await amount.fill(value);
      if (desktop) await send.press('Enter');
      else await send.click();
      const pending = requests.getByRole('listitem').filter({ hasText: `${normalized} TON · pending` });
      await pending.getByText('To Vimmy studio', { exact: true }).waitFor();
      assert(await detail.getByRole('button', { name: 'Offer', exact: true }).isHidden(), 'no second pending offer');
      await close();
    }

    await profile.selectOption({ label: 'Diamond studio' });
    assert(await card.isHidden(), 'another profile’s drawing does not start in My');
    await findVimmy();
    await makeOffer(firstAmount, true);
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
    await makeOffer(secondAmount);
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
    await diamond.getByText('0.001 TON · accepted').waitFor();
    assert.equal(await mark.innerText(), '1 OFFER');
    await rooms.getByRole('button', { name: 'Decline', exact: true }).click();
    await rooms.getByText('0.1 TON · declined').waitFor();
    assert(await mark.isHidden());
    await close();

    await profile.selectOption({ label: 'Rooms studio' });
    assert(await card.isHidden(), 'resolved outgoing offers no longer pin a drawing in My');
    await findVimmy();
    await card.click();
    await requests.getByText('0.1 TON · declined').waitFor();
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
