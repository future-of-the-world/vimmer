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
    const offers = detail.locator('#offers-view');
    const picture = detail.locator('#detail-picture');
    const panel = detail.locator('#detail-offers');
    // Exercise the dormant flow without making it available in the shipped page.
    const revealOfferContent = () => page.locator('#offer-panel-content').evaluate(element => { element.hidden = false; });
    const drawingCard = detail.locator('.drawing-card');
    const withdrawn = detail.getByRole('button', { name: 'Withdrawn', exact: true });
    const activeTab = detail.getByRole('button', { name: 'Active', exact: true });
    const desktop = !device.hasTouch;
    const amount = detail.getByLabel('Mock TON amount');
    const draw = detail.getByRole('button', { name: 'Draw', exact: true });
    const send = detail.getByRole('button', { name: 'Send', exact: true });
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
    async function checkBlankPanel() {
      const pictureBox = await picture.boundingBox();
      await offers.click();
      assert.equal(await offers.innerText(), 'Drawing');
      assert(await picture.isHidden());
      assert.deepEqual(await panel.boundingBox(), pictureBox, 'the blank panel occupies the preview area');
      assert.equal((await panel.innerText()).trim(), '', 'no offer content is visible');
      assert.equal(await panel.getByRole('button').count(), 0);
      assert.equal(await panel.getByRole('textbox').count(), 0);
      if (desktop) {
        await offers.press('l');
        assert(await selected(offers), 'hidden controls cannot take keyboard focus');
      }
      await offers.click();
      assert(await picture.isVisible() && await panel.isHidden(), 'Drawing restores the preview');
    }
    async function makeOffer(value, { invalid = false, existing = '' } = {}) {
      const normalized = value.replace(',', '.');
      await card.click();
      const drawBox = await draw.boundingBox(), offersBox = await offers.boundingBox();
      assert.equal(await detail.getByRole('group', { name: 'Drawing actions' }).getByRole('button').count(), 2);
      assert(drawBox.y === offersBox.y && drawBox.x + drawBox.width < offersBox.x, 'Draw and Offers are side by side');
      const pictureBox = await picture.boundingBox(), cardBox = await drawingCard.boundingBox();
      assert.equal(await offers.innerText(), existing ? 'Offers · 1' : 'Offers');
      await offers.click();
      assert(await selected(offers));
      assert(await picture.isHidden() && await activeTab.isVisible());
      assert.equal(await offers.innerText(), 'Drawing');
      assert(await amount.isVisible() && await send.isVisible());
      assert.deepEqual(await panel.boundingBox(), pictureBox, 'Offers replaces the entire preview');
      assert.deepEqual(await drawingCard.boundingBox(), cardBox, 'opening Offers does not resize or move the card');
      assert.deepEqual(await draw.boundingBox(), drawBox, 'Draw stays in place');
      assert.deepEqual(await offers.boundingBox(), offersBox, 'Drawing occupies the Offers button slot');
      assert.equal(await detail.getByText('Mock offers stay in this browser.', { exact: false }).count(), 0);
      if (existing) {
        await requests.getByText(existing).waitFor();
        assert.equal(await requests.getByRole('button').count(), 0, 'another bidder’s offers are read-only');
      }
      if (invalid) {
        await amount.fill('2');
        await offers.click();
        assert(await picture.isVisible() && await panel.isHidden() && await selected(offers));
        assert.deepEqual(await picture.boundingBox(), pictureBox, 'Drawing restores the original preview area');
        await offers.click();
        assert.equal(await amount.inputValue(), '', 'leaving the panel discards the unsent amount');
      }
      if (invalid && desktop) {
        await amount.focus();
        assert(await amount.evaluate(input => {
          const field = getComputedStyle(input), draft = getComputedStyle(document.getElementById('draft-name-input'));
          return field.backgroundColor === draft.backgroundColor && field.color === draft.color &&
            field.outlineStyle === 'solid';
        }), 'the selected amount is a light draft-style field with a focus outline');
        await amount.press('Escape');
        assert(await selected(draw) && await amount.isHidden() && await offers.isVisible(),
          'Escape from an empty amount returns to Draw without closing the card');
        await draw.press('l');
        assert(await selected(offers));
        await offers.press('Enter');
        await offers.press('l');
        assert(await selected(activeTab));
        await activeTab.press('l');
        await withdrawn.press('l');
        assert(await selected(amount));
        await amount.fill(value);
        await page.keyboard.insertText('.25');
        assert.equal(await amount.inputValue(), value, 'reject a second decimal separator without changing the amount');
        await page.keyboard.down('Escape');
        await page.keyboard.down('Escape');
        await page.keyboard.up('Escape');
        assert(await selected(send) && await requests.isHidden(), 'Escape selects Send without submitting or closing');
        await send.press('h');
        assert(await selected(amount));
        await amount.press('j');
        await amount.press('k');
        assert(await selected(amount), 'j and k do not move focus in the detail dialog');
        await amount.press('h');
        assert(await selected(withdrawn), 'h returns to the last filter');
        await withdrawn.press('l');
        assert(await selected(amount), 'l advances from the filters to the amount');
        await amount.hover();
        assert(await selected(amount));
        await send.hover();
        assert(await selected(send));
        await send.press('h');
        await amount.press('l');
        assert(await selected(send), 'right moves from the amount to Send');
        await send.press('h');
        await amount.press('Enter');
        assert(await selected(send) && await requests.isHidden(), 'Enter in the amount field selects Send');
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
      const active = requests.getByRole('listitem').filter({ hasText: `${normalized} TON · active` });
      await active.getByText('To Vimmy studio', { exact: true }).waitFor();
      assert(await picture.isHidden() && await offers.isVisible(), 'sending shows the offer in the preview area');
      assert.deepEqual(await panel.boundingBox(), pictureBox);
      assert.deepEqual(await offers.boundingBox(), offersBox, 'sending keeps the Drawing toggle in place');
      if (existing) await requests.getByText(existing).waitFor();
      assert(await amount.isHidden(), 'no second active offer');
      await offers.click();
      assert(await picture.isVisible() && await requests.isHidden(), 'Drawing hides the inbox');
      assert(await selected(offers), 'returning from the inbox focuses Offers');
      await close();
      assert.equal(await mark.innerText(), 'OFFERED', 'Find marks outgoing active offers');
      assert.equal(await card.getAttribute('aria-description'), 'OFFERED');
    }

    await profile.selectOption({ label: 'Diamond studio' });
    assert(await card.isHidden(), 'another profile’s drawing does not start in My');
    await findVimmy();
    await card.click();
    await checkBlankPanel();
    await close();
    await revealOfferContent();
    await makeOffer(firstAmount, { invalid: true });
    await mine.click();
    assert.equal(await mark.innerText(), 'OFFERED');
    await page.reload();
    await profile.selectOption({ label: 'Diamond studio' });
    assert.equal(await mark.innerText(), 'OFFERED', 'the active request survives reload');
    await card.click();
    assert(await picture.isVisible() && await requests.isHidden());
    assert.equal(await offers.innerText(), 'Offers · 1');
    const storedOffers = () => page.evaluate(() => localStorage.getItem('vimmers-mock-offers-v1'));
    const before = await storedOffers();
    await checkBlankPanel();
    assert.equal(await storedOffers(), before, 'the blank panel does not change saved offers');
    await revealOfferContent();
    const bidderPictureBox = await picture.boundingBox();
    await offers.click();
    assert.equal(await offers.innerText(), 'Drawing');
    assert(await picture.isHidden() && await draw.isVisible());
    assert.deepEqual(await panel.boundingBox(), bidderPictureBox, 'bidder history also replaces the preview');
    await requests.getByRole('button', { name: 'Withdraw', exact: true }).waitFor();
    assert.equal(await requests.getByRole('button', { name: 'Accept', exact: true }).count(), 0);
    await close();

    await profile.selectOption({ label: 'Rooms studio' });
    await findVimmy();
    assert(await mark.isHidden(), 'other bids do not give a bidder an OFFERED badge');
    await makeOffer(secondAmount, { existing: 'From Diamond studio' });
    await mine.click();
    await profile.selectOption({ label: 'Vimmy studio' });
    assert.equal(await mark.innerText(), '2 OFFERS');
    await findVimmy();
    assert.equal(await mark.innerText(), '2 OFFERS', 'Find shows incoming offers before the ownership badge');
    await card.click();
    assert.equal(await offers.innerText(), 'Offers · 2');
    const drawBox = await draw.boundingBox(), offersBox = await offers.boundingBox();
    const cardBox = await drawingCard.boundingBox(), pictureBox = await picture.boundingBox();
    assert(drawBox.y === offersBox.y && drawBox.x + drawBox.width < offersBox.x &&
      Math.abs(drawBox.width - offersBox.width) < 1, 'owners get Draw and Offers side by side');
    if (desktop) {
      await draw.focus();
      await draw.press('k');
      assert(await selected(draw), 'up does not jump to Offers');
      await draw.press('l');
      assert(await selected(offers), 'right from Draw reaches Offers');
      await offers.press('l');
      assert(await selected(offers), 'right stops at Offers in the drawing view');
      await offers.press('h');
      assert(await selected(draw), 'left from Offers returns to Draw');
      await draw.press('l');
      await offers.press('Enter');
      assert(await selected(offers), 'the owner toggle keeps focus');
      await offers.press('l');
      assert(await selected(activeTab), 'l advances from Drawing to the first filter');
      await activeTab.press('l');
      assert(await selected(withdrawn), 'l advances to the Withdrawn filter');
    } else await offers.click();
    assert(await picture.isHidden() && await amount.isHidden(), 'the owner has no offer form');
    assert.equal(await offers.innerText(), 'Drawing');
    assert.deepEqual(await panel.boundingBox(), pictureBox, 'owner offers replace the exact preview area');
    assert.deepEqual(await drawingCard.boundingBox(), cardBox, 'switching does not resize or move the card');
    assert.deepEqual(await draw.boundingBox(), drawBox, 'Draw stays in place');
    assert.deepEqual(await offers.boundingBox(), offersBox, 'the toggle stays in place');
    await offers.click();
    assert(await picture.isVisible() && await panel.isHidden());
    assert.equal(await offers.innerText(), 'Offers · 2');
    await offers.click();
    const diamond = requests.getByRole('listitem').filter({ hasText: 'From Diamond studio' });
    const rooms = requests.getByRole('listitem').filter({ hasText: 'From Rooms studio' });
    assert.equal(await requests.getByRole('listitem').first().innerText(), await rooms.innerText(), 'highest amount first');
    assert.equal(await requests.getByRole('button', { name: /Decline|Withdraw/ }).count(), 0);
    await diamond.getByRole('button', { name: 'Accept', exact: true }).focus();
    await page.keyboard.press('Enter');
    await diamond.waitFor({ state: 'detached' });
    assert.equal(await mark.innerText(), '1 OFFER');
    await withdrawn.click();
    await detail.getByText('No withdrawn offers.').waitFor();
    await activeTab.click();
    await rooms.getByRole('button', { name: 'Accept', exact: true }).click();
    await detail.getByText('No active offers.').waitFor();
    assert.equal(await mark.innerText(), 'YOURS', 'Find restores the ownership badge when no active offers remain');
    assert(await offers.isEnabled(), 'Drawing can still leave the inbox after the last offer is accepted');
    assert.deepEqual(await drawingCard.boundingBox(), cardBox, 'offer status feedback fits inside the preview area');
    await offers.click();
    assert.equal(await offers.innerText(), 'Offers');
    assert(await offers.isVisible() && await offers.isDisabled(), 'no offers leaves a visible disabled button');
    assert(await selected(draw));
    if (desktop) {
      await offers.hover({ force: true });
      await draw.press('l');
      assert(await selected(draw), 'hover and keyboard focus skip disabled Offers');
      assert(await offers.evaluate(button => !button.classList.contains('is-selected')));
    }
    await close();

    await mine.click();
    await profile.selectOption({ label: 'Rooms studio' });
    assert(await card.isHidden(), 'resolved outgoing offers no longer pin a drawing in My');
    await findVimmy();
    await makeOffer('3');
    await mine.click();
    await card.click();
    await offers.click();
    await requests.getByRole('button', { name: 'Withdraw', exact: true }).click();
    await detail.getByText('No active offers.').waitFor();
    assert(await amount.isVisible(), 'withdrawing makes the form available again');
    assert.equal(await detail.getByText('Offer withdrawn.', { exact: true }).count(), 0);
    await withdrawn.click();
    await requests.getByText('3 TON · withdrawn').waitFor();
    assert.equal(await requests.getByRole('button').count(), 0, 'withdrawn offers are read-only');
    await close();
    assert(await card.isHidden());
    await profile.selectOption({ label: 'Diamond studio' });
    await findVimmy();
    await card.click();
    await offers.click();
    await withdrawn.click();
    await detail.getByText('No withdrawn offers.').waitFor();
    await close();
    await mine.click();
    await profile.selectOption({ label: 'Vimmy studio' });
    assert(await card.isVisible(), 'handling a mock offer does not transfer ownership');
    assert(await mark.isHidden(), 'withdrawn offers do not count as incoming');
    await card.click();
    assert.equal(await offers.innerText(), 'Offers');
    assert(await offers.isEnabled(), 'withdrawn-only history is still available');
    await offers.click();
    await withdrawn.click();
    await requests.getByText('3 TON · withdrawn').waitFor();
    await close();

    // Seed enough requests to exercise page boundaries without creating wallets.
    await page.evaluate(() => {
      const key = 'vimmers-mock-offers-v1';
      const offers = JSON.parse(localStorage.getItem(key));
      const { itemId, to } = offers.at(-1);
      const seeds = Array.from({ length: 41 }, (_, i) => ({
        itemId, to, id: `seed-${i}`, from: `wallet:${i}`, sender: `Sender ${i}`,
        amount: `1000000000.${String(i).padStart(9, '0')}`, status: i === 0 ? 'pending' : 'active',
      }));
      offers.push(...seeds, { ...seeds[0], id: 'legacy', status: 'declined' },
        { ...seeds[0], id: 'other-item', itemId: 'other-item' },
        { ...seeds[1], id: 'newer-withdrawal', status: 'withdrawn', withdrawnAt: 2000 },
        { ...seeds[2], id: 'older-withdrawal', status: 'withdrawn', withdrawnAt: 1000 });
      localStorage.setItem(key, JSON.stringify(offers));
    });
    await page.reload();
    await revealOfferContent();
    await profile.selectOption({ label: 'Vimmy studio' });
    await card.click();
    assert.equal(await offers.innerText(), 'Offers · 41');
    await offers.click();
    assert.equal(await requests.getByRole('listitem').count(), 20);
    assert(await panel.evaluate(element => element.scrollHeight > element.clientHeight), 'busy inbox scrolls within the preview');
    await requests.getByRole('listitem').first().getByText('From Sender 40').waitFor();
    const next = detail.getByRole('button', { name: 'Next', exact: true });
    await next.click();
    await next.click();
    assert.equal(await requests.getByRole('listitem').count(), 1);
    await requests.getByText('1000000000.000000000 TON · active').waitFor();
    await requests.getByText('From Sender 0').waitFor();
    assert(await next.isDisabled());
    await withdrawn.click();
    const historyRows = requests.getByRole('listitem');
    assert.equal(await historyRows.count(), 3, 'legacy declined offers are excluded');
    await historyRows.nth(1).getByText('From Sender 1').waitFor();
    await historyRows.nth(2).getByText('From Sender 2').waitFor();
    await activeTab.click();
    await requests.getByRole('listitem').first().getByText('From Sender 40').waitFor();
    await page.context().close();
  }
  console.log('Blank Offers panel, saved offers, and dormant offer actions verified on desktop and phone');
} finally {
  await browser.close();
}
