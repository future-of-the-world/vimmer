import { compileVmsToVma, renderVmaPreview, renderDraftPreview } from '../vimmer-preview-core.mjs';
import { bindPointerFocus } from '../pointer-focus.mjs';
import { bindBackdropDismiss, drawingSizeLabel } from '../drawing-dialog.mjs';
import { canvasSite, receiveDrawing, sendDrawing } from '../drawing-handoff.mjs';
import { loadMockMints, saveMockMint } from './mock-mints.mjs';
import { directionalTarget, isDirectionKey } from './spatial-focus.mjs';
import { compareOfferAmounts, isOfferAmountDraft, mockOffersKey, readMockOffers, resolveMockOffer, sendMockOffer } from './mock-offers.mjs';

const ui = Object.fromEntries(['mobile-address', 'desktop-address', 'wallet-button', 'wallet-note', 'my-items',
  'shelf-tools', 'contract', 'refresh', 'shelf-status', 'drawings', 'more'].map(id => [id, document.getElementById(id)]));
const walletButton = ui['wallet-button'];
const walletNote = ui['wallet-note'];
const mine = ui['my-items'];
const find = document.getElementById('find-items');
const prompt = document.getElementById('find-prompt');
const query = document.getElementById('find-name');
let finding = false, returnFocus;
const status = ui['shelf-status'];
const { mode, tonModule: moduleUrl } = document.body.dataset;
const mock = mode === 'mock';
const hoverFocus = matchMedia('(any-hover: hover) and (any-pointer: fine)');
const canHoverFocus = () => hoverFocus.matches && !document.documentElement.hasAttribute('data-phone');
const offerDemo = mock && new URLSearchParams(location.search).get('offers') === 'demo';
const studioProfiles = [
  { key: 'studio:vimmy', address: 'Vimmy studio' },
  { key: 'studio:diamond', address: 'Diamond studio' },
  { key: 'studio:rooms', address: 'Rooms studio' },
];
let offers = [];
function reloadOffers() {
  try { offers = readMockOffers(); }
  catch { offers = []; }
}
if (mock) {
  reloadOffers();
  window.addEventListener('storage', event => {
    if (event.key !== mockOffersKey && event.key !== null) return;
    reloadOffers();
    update();
    updateOffer();
  });
}
const cards = [];
const samplePreviews = new WeakMap();
let reader, wallet, account, openingWallet = false;
let cursor = -1n, pending = 0, done = false, busy = false, scanError;
const networkName = network => network === 'testnet' ? 'Testnet' : 'Mainnet';
const explorer = address => `https://${reader.network === 'testnet' ? 'testnet.' : ''}tonviewer.com/${encodeURIComponent(address)}`;
const shortWallet = address => `${address.slice(0, 4)}...${address.slice(-4)}`;
const walletKey = () => account?.key;
function owns(item) {
  if (!item) return false;
  return item.ownerKey ? item.ownerKey === walletKey() : !!item.mockMint;
}
const requestsFor = item => mock && walletKey() && item?.id ? offers.filter(request =>
  request.itemId === item.id && (request.from === walletKey() || request.to === walletKey())) : [];
const offerCount = count => `${count} ${count === 1 ? 'OFFER' : 'OFFERS'}`;

function node(tag, text, cls) {
  const element = document.createElement(tag);
  if (text) element.textContent = text;
  if (cls) element.className = cls;
  return element;
}

async function scriptFor(item) {
  if (item.source != null) return item.source;
  const response = await fetch(item.sourceUrl);
  if (!response.ok) throw new Error('Sample unavailable');
  return response.text();
}

function previewBytes(item) {
  if (item.bytes) return item.bytes;
  // Compile samples once so their previews and playback use the same picture as mints.
  if (!samplePreviews.has(item)) {
    samplePreviews.set(item, scriptFor(item).then(compileVmsToVma).catch(error => {
      samplePreviews.delete(item);
      throw error;
    }));
  }
  return samplePreviews.get(item);
}

function drawingSvg(label) {
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  svg.setAttribute('role', 'img');
  svg.setAttribute('aria-label', label);
  return svg;
}

function preview(item) {
  const stage = node('div', '', 'vimmers-stage');
  const picture = drawingSvg(`Preview of ${item.handle}`);
  const fallback = node('span', 'Rendering…');
  stage.append(picture, fallback);
  (async () => {
    try {
      const dimensions = await renderVmaPreview(picture, await previewBytes(item));
      fallback.remove();
      stage.append(drawingSizeLabel(dimensions));
    } catch {
      picture.setAttribute('hidden', '');
      fallback.textContent = 'Preview unavailable';
    }
  })();
  return stage;
}

const detail = document.getElementById('drawing-detail');
const detailPicture = document.getElementById('detail-picture');
const detailPreview = document.getElementById('detail-preview');
const drawNote = document.getElementById('draw-note');
const [offersBack, activeOfferFilter, withdrawnFilter, emptyOffers, pages, prevPage, pageLabel, nextPage] =
  ['offers-back', 'offers-active', 'offers-withdrawn', 'offers-empty', 'offers-pages', 'offers-prev', 'offers-page', 'offers-next']
    .map(id => document.getElementById(id));
const offersPerPage = 20;
const actionRow = detail.querySelector('.detail-actions');
const [draw, offersView, offer] = actionRow.querySelectorAll('button');
const offerPanel = document.getElementById('detail-offers');
const offerList = document.getElementById('offer-requests');
const offerForm = document.getElementById('offer-form');
const offerAmount = document.getElementById('offer-amount');
const offerNote = document.getElementById('offer-note');
const send = offerForm.querySelector('button');
const inlineOffer = canHoverFocus() && matchMedia('(pointer: fine)').matches;
let selectedAction, detailItem, launchToken, composingOffer = false, amountDraft = '';
let viewingOffers = false, offerFilter = 'active', offerPage = 0;

if (inlineOffer) {
  actionRow.append(offerForm);
  offerAmount.placeholder = 'Mock TON amount';
  send.textContent = 'Offer';
}
offerAmount.addEventListener('beforeinput', event => {
  if (event.data == null) return;
  const { value, selectionStart, selectionEnd } = offerAmount;
  if (!isOfferAmountDraft(value.slice(0, selectionStart) + event.data + value.slice(selectionEnd))) {
    event.preventDefault();
  }
});
offerAmount.addEventListener('input', () => {
  // Reject the entire edit when beforeinput did not expose the inserted text.
  if (isOfferAmountDraft(offerAmount.value)) amountDraft = offerAmount.value;
  else offerAmount.value = amountDraft;
});
function clearOfferAmount() {
  offerAmount.value = amountDraft = '';
}
const detailControls = () => detail.querySelectorAll('button, #offer-amount');
function selectAction(control) {
  selectedAction = control;
  for (const action of detailControls()) {
    action.classList.toggle('is-selected', action === control);
  }
}
function updateOffer() {
  const ownItem = owns(detailItem);
  const requests = requestsFor(detailItem);
  const activeRequests = requests.filter(request => request.status === 'active');
  const sent = activeRequests.some(request => request.from === walletKey());
  const knownOwner = !!detailItem?.id && !!detailItem.ownerKey && !!walletKey();
  const ownerOffers = mock && ownItem;
  const hasOffersView = mock && (knownOwner || ownerOffers);
  const canOffer = knownOwner && !ownItem && !sent;
  if (!canOffer) composingOffer = false;
  if (!hasOffersView) viewingOffers = false;
  const ownerInbox = viewingOffers && ownerOffers;
  const bidderInbox = viewingOffers && !ownerOffers;
  offer.hidden = ownItem || sent || (inlineOffer && composingOffer);
  offer.disabled = !canOffer;
  offersView.hidden = !hasOffersView;
  offersView.disabled = ownerOffers && !ownerInbox && !activeRequests.length &&
    !requests.some(request => request.status === 'withdrawn');
  offersView.textContent = ownerInbox ? 'Drawing' : activeRequests.length ? `Offers · ${activeRequests.length}` : 'Offers';
  offersBack.hidden = !bidderInbox;
  detailPreview.toggleAttribute('data-owner-offers', ownerInbox);
  detailPicture.hidden = actionRow.hidden = drawNote.hidden = bidderInbox;
  offerPanel.hidden = !viewingOffers;
  if (ownerInbox && offerNote.parentElement !== offerPanel) offerList.before(offerNote);
  if (!ownerInbox && offerNote.parentElement === offerPanel) actionRow.after(offerNote);

  const activeFilter = offerFilter === 'active' ? activeOfferFilter : withdrawnFilter;
  activeOfferFilter.setAttribute('aria-pressed', String(activeFilter === activeOfferFilter));
  withdrawnFilter.setAttribute('aria-pressed', String(activeFilter === withdrawnFilter));
  const filtered = !viewingOffers ? [] : offerFilter === 'active'
    ? activeRequests.sort(compareOfferAmounts)
    // Older mock records lack a withdrawal timestamp; show them newest placement first.
    : requests.filter(request => request.status === 'withdrawn').reverse()
      .sort((a, b) => (b.withdrawnAt ?? 0) - (a.withdrawnAt ?? 0));
  const pageCount = Math.ceil(filtered.length / offersPerPage);
  offerPage = Math.min(offerPage, Math.max(0, pageCount - 1));
  pages.hidden = pageCount < 2;
  prevPage.disabled = offerPage === 0;
  nextPage.disabled = offerPage + 1 >= pageCount;
  pageLabel.textContent = pageCount ? `Page ${offerPage + 1} of ${pageCount}` : '';
  const start = offerPage * offersPerPage;
  const hadRequestFocus = offerList.contains(selectedAction);
  offerList.replaceChildren(...filtered.slice(start, start + offersPerPage).map(request => {
    const outgoing = request.from === walletKey();
    const row = node('li');
    const summary = node('div');
    summary.append(node('strong', `${request.amount} TON · ${request.status}`));
    const recipient = studioProfiles.find(profile => profile.key === request.to)?.address ?? 'drawing owner';
    summary.append(node('div', outgoing ? `To ${recipient}` : `From ${request.sender}`, 'offer-party'));
    row.append(summary);
    if (request.status === 'active') {
      const rowActions = node('div', '', 'offer-request-actions');
      const [label, status] = outgoing ? ['Withdraw', 'withdrawn'] : ['Accept', 'accepted'];
      const button = node('button', label, 'vimmers-button');
      button.type = 'button';
      button.addEventListener('click', () => {
        changeOffers(() => resolveMockOffer(request.id, walletKey(), status), `Offer ${status}.`);
      });
      rowActions.append(button);
      row.append(rowActions);
    }
    return row;
  }));
  offerList.hidden = filtered.length === 0;
  emptyOffers.hidden = !offerList.hidden;
  emptyOffers.textContent = `No ${offerFilter} offers.`;
  offerForm.hidden = !composingOffer || (viewingOffers && offerFilter !== 'active');
  if (detail.open && (hadRequestFocus || (selectedAction &&
      (selectedAction.disabled || selectedAction.closest('[hidden]'))))) {
    const fallback = viewingOffers ? activeFilter : draw;
    selectAction(fallback);
    fallback.focus({ preventScroll: true });
  }
}
function changeOffers(change, message) {
  try {
    offers = change();
    composingOffer = false;
    clearOfferAmount();
    offerNote.textContent = message;
    update();
    updateOffer();
    return true;
  } catch (error) {
    offerNote.textContent = error.message || 'Could not save this mock offer.';
    return false;
  }
}
function showOffers(show) {
  viewingOffers = show;
  offerFilter = 'active';
  offerPage = 0;
  composingOffer = false;
  offerNote.textContent = '';
  clearOfferAmount();
  updateOffer();
  if (viewingOffers) offerPanel.scrollTop = 0;
  const target = !offersBack.hidden ? offersBack : offersView.disabled ? draw : offersView;
  target.focus();
}
offersView.addEventListener('click', () => showOffers(!viewingOffers));
offersBack.addEventListener('click', () => showOffers(false));
for (const [button, filter] of [[activeOfferFilter, 'active'], [withdrawnFilter, 'withdrawn']]) {
  button.addEventListener('click', () => {
    if (offerFilter === filter) return;
    offerFilter = filter;
    offerPage = 0;
    updateOffer();
  });
}
for (const [button, step] of [[prevPage, -1], [nextPage, 1]]) {
  button.addEventListener('click', () => {
    offerPage += step;
    updateOffer();
    if (button.disabled) (step < 0 ? nextPage : prevPage).focus();
  });
}
offer.addEventListener('click', () => {
  if (!mock || offer.disabled) return;
  composingOffer = true;
  if (!inlineOffer) {
    viewingOffers = true;
    offerFilter = 'active';
    offerPage = 0;
  }
  offerNote.textContent = '';
  updateOffer();
  offerAmount.focus();
});
offerForm.addEventListener('submit', event => {
  event.preventDefault();
  if (!mock || !composingOffer || offer.disabled) return;
  if (changeOffers(() => {
    const saved = sendMockOffer(detailItem, account, offerAmount.value);
    viewingOffers = true;
    offerFilter = 'active';
    offerPage = 0;
    return saved;
  }, 'Offer sent.')) {
    offerList.querySelector('button')?.focus();
  }
});
function navigateDetail(key) {
  const controls = [...detailControls()];
  if (!detailPreview.hasAttribute('data-owner-offers')) return directionalTarget(selectedAction, controls, key);
  const inOfferPanel = control => offerPanel.contains(control);
  if (inOfferPanel(selectedAction)) {
    // Let focus scroll through the list before leaving its viewport for the footer.
    return directionalTarget(selectedAction, controls.filter(inOfferPanel), key) ??
      directionalTarget(selectedAction, controls.filter(control => !inOfferPanel(control)), key);
  }
  const { top, bottom } = offerPanel.getBoundingClientRect();
  return directionalTarget(selectedAction, controls.filter(control => {
    if (!inOfferPanel(control)) return true;
    const rect = control.getBoundingClientRect();
    return rect.top >= top && rect.bottom <= bottom;
  }), key);
}
bindPointerFocus(actionRow, 'button, #offer-amount', canHoverFocus, offerAmount);
bindPointerFocus(detail.querySelector('header'), 'button', canHoverFocus);
bindPointerFocus(offerPanel, 'button', canHoverFocus);
detail.addEventListener('focusin', event => {
  if (event.target.matches('button, #offer-amount')) selectAction(event.target);
});
detail.addEventListener('keydown', event => {
  if (event.metaKey || event.altKey || event.ctrlKey || event.shiftKey || event.isComposing) return;
  if (inlineOffer && event.key === 'Escape' && event.repeat) {
    event.preventDefault();
    return;
  }
  if (inlineOffer && event.target === offerAmount) {
    if (event.key === 'Escape' || event.key === 'Enter') {
      event.preventDefault();
      if (event.repeat) return;
      if (offerAmount.value) send.focus();
      else if (event.key === 'Escape') {
        composingOffer = false;
        offerNote.textContent = '';
        updateOffer();
        draw.focus();
      }
      return;
    }
  } else if (event.target.matches('input, textarea, select')) return;
  if (event.key !== 'Enter' && !isDirectionKey(event.key)) return;
  event.preventDefault();
  if (event.repeat || !selectedAction) return;
  if (event.key === 'Enter') selectedAction.click();
  else navigateDetail(event.key)?.focus();
});
bindBackdropDismiss(detail, () => detail.close(), detail.querySelector('.drawing-card'));
detail.addEventListener('close', () => {
  launchToken = detailItem = selectedAction = null;
  composingOffer = viewingOffers = false;
  offerFilter = 'active';
  offerPage = 0;
  offerNote.textContent = '';
  clearOfferAmount();
  updateOffer();
  detailPicture.replaceChildren();
});

draw.addEventListener('click', async () => {
  if (!detailItem || launchToken) return;
  const item = detailItem, token = launchToken = {};
  try {
    await sendDrawing(new URL('/canvas?from=vimmers', canvasSite), async () => ({
      kind: 'vma', data: (await previewBytes(item)).slice().buffer,
    }));
    if (launchToken === token && detail.open) detail.close();
  } catch {
    if (launchToken === token) drawNote.textContent =
      'Could not open this drawing. Allow pop-ups and try again.';
  } finally {
    if (launchToken === token) launchToken = null;
  }
});

// A deliberate mouse move onto a result hands off focus even while Find is editing.
bindPointerFocus(ui.drawings, 'li[aria-haspopup="dialog"]', () => canHoverFocus() && !modalOpen(), query);

function drawingCard(item) {
  const li = node('li');
  li.tabIndex = 0;
  li.setAttribute('aria-label', item.handle);
  li.setAttribute('aria-haspopup', 'dialog');
  const info = node('div', '', 'vimmers-info');
  const mark = node('span', '', 'drawing-mark');
  mark.hidden = true;
  info.append(node('h3', item.handle), mark);
  li.append(preview(item), info);
  li.addEventListener('click', () => {
    if (detail.open) return;
    li.focus({ preventScroll: true }); // Native dialog restores this card on close.
    detailItem = item;
    drawNote.textContent = '';
    updateOffer();
    selectAction(draw);
    document.getElementById('detail-name').textContent = item.handle;
    detailPicture.replaceChildren(preview(item));
    detail.showModal();
    detail.focus({ preventScroll: true });
  });
  return { element: li, item, mark };
}

function card(item) {
  const entry = drawingCard(item);
  cards.push(entry);
  ui.drawings.append(entry.element);
}

function activeOfferBadge(item) {
  const active = requestsFor(item).filter(request => request.status === 'active');
  const incoming = active.filter(request => request.to === walletKey()).length;
  const outgoing = active.some(request => request.from === walletKey());
  return { outgoing, label: outgoing ? 'OFFERED' : incoming ? offerCount(incoming) : '' };
}

function markCard(entry, label) {
  entry.mark.textContent = label;
  entry.mark.hidden = !label;
  if (label) entry.element.setAttribute('aria-description', label);
  else entry.element.removeAttribute('aria-description');
}

function syncFilters() {
  mine.setAttribute('aria-pressed', String(!finding));
  find.setAttribute('aria-pressed', String(finding));
  prompt.hidden = !finding;
  mine.disabled = mode === 'live' && !reader;
}

function update() {
  syncFilters();
  if (!finding) return renderShelf();

  const nameQuery = query.value.trim();
  const prefix = nameQuery.toLowerCase();
  let first, exact;
  for (const entry of cards) {
    const { element, item } = entry;
    const name = item.handle.toLowerCase();
    element.hidden = !prefix || !name.startsWith(prefix);
    markCard(entry, activeOfferBadge(item).label || (owns(item) ? 'YOURS' : ''));
    if (!element.hidden) first ??= element;
    if (name === prefix) exact ??= element;
  }
  if (exact && ui.drawings.firstElementChild !== exact) ui.drawings.prepend(exact);
  status.textContent = prefix && !first ? `No names start with ${nameQuery}${reader && !done ? ' on pages scanned' : ''}` : '';
  if (reader) {
    ui.more.hidden = done;
    ui.more.disabled = ui.refresh.disabled = busy;
    ui.more.textContent = busy ? 'Scanning…' : scanError ? 'Retry page' : 'Scan next page ↓';
    if (scanError) status.textContent = `Could not read Vimmers. ${scanError}`;
  }
}

function renderShelf() {
  const { more, refresh } = ui;
  const walletKey = account?.key;
  let visible = 0, visibleLocal = 0;
  for (const entry of cards) {
    const { item, element } = entry;
    const owned = owns(item);
    const { outgoing, label } = activeOfferBadge(item);
    element.hidden = !owned && !outgoing;
    markCard(entry, label);
    if (!element.hidden) {
      if (item.mockMint) visibleLocal++;
      else visible++;
    }
  }
  if (!reader) {
    if (mode !== 'live') status.textContent = visible || visibleLocal ? '' : offerDemo
      ? 'No drawings found for this profile.' : 'Studio samples aren’t owned by wallets.';
    return;
  }
  more.hidden = done || !walletKey;
  more.disabled = busy;
  more.textContent = busy ? 'Scanning…' : scanError ? 'Retry page' : 'Scan next page ↓';
  refresh.disabled = busy;
  const count = `${visible} ${visible === 1 ? 'drawing' : 'drawings'}`;
  const skipped = pending ? ` ${pending} pending ${pending === 1 ? 'claim' : 'claims'} skipped.` : '';
  if (!walletKey) status.textContent = 'Connect to see your wallet’s drawings.';
  else if (busy) status.textContent = 'Reading TON… Each page can take a few seconds.';
  else if (scanError) status.textContent = `Could not read Vimmers. ${scanError} Retry this page or refresh.`;
  else if (!done) status.textContent = `${count} owned on pages scanned. Scan the next page to continue.${skipped}`;
  else if (!visible) status.textContent = `No drawings found for this wallet.${skipped}`;
  else status.textContent = `${count} owned by this wallet.${skipped}`;
}

async function scan(refresh = false) {
  if (!reader || busy || (done && !refresh)) return;
  if (refresh) {
    cursor = -1n;
    pending = 0;
    done = false;
    for (let i = cards.length - 1; i >= 0; i--) {
      if (cards[i].item.mockMint) continue;
      cards[i].element.remove();
      cards.splice(i, 1);
    }
  }
  scanError = undefined;
  busy = true;
  update();
  try {
    const page = await reader.page(cursor);
    page.items.forEach(card);
    ({ cursor, done } = page);
    pending += page.pending;
  } catch (error) {
    scanError = error instanceof Error ? error.message : 'TON RPC unavailable.';
  } finally {
    busy = false;
    update();
  }
}

mine.addEventListener('click', showMine);
mine.addEventListener('focus', showMine);
function enterFind(from, edit) {
  if (!finding) {
    returnFocus = from === find || from === document.body ? mine : from;
    finding = true;
    update();
  }
  if (edit) query.focus();
}
find.addEventListener('focus', event => enterFind(event.relatedTarget ?? find, false));
find.addEventListener('click', () => enterFind(find, true));
query.addEventListener('input', update);
query.addEventListener('keydown', event => {
  if (event.isComposing || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey ||
      !['Enter', 'ArrowDown'].includes(event.key)) return;
  event.preventDefault();
  if (!event.repeat) ui.drawings.querySelector('li:not([hidden])')?.focus();
});
ui.more.addEventListener('click', () => { void scan(); });
ui.refresh.addEventListener('click', () => { void scan(true); });

const activeFilter = () => finding ? find : mine;
function navigateGallery(key, active) {
  if (active === document.body) {
    // These are entry shortcuts: no control has focus to navigate from yet.
    if (key === 'l') (ui.drawings.querySelector('li:not([hidden])') ?? activeFilter()).focus();
    if (key === 'j') find.focus();
    return;
  }
  const main = document.querySelector('main');
  if (!main.contains(active)) return;
  const fromCard = active.parentElement === ui.drawings;
  const filter = activeFilter();
  const controls = [...main.querySelectorAll('button, a[href], select, #find-name, #drawings li')]
    .filter(control => !(fromCard && (control === mine || control === find) && control !== filter));
  // Enter the name field across the desktop rail; at compact widths it's below the filters.
  const search = active === find && (key === 'l' || key === 'j')
    ? directionalTarget(active, [query], key, true) : null;
  const next = search ?? directionalTarget(active, controls, key) ??
    (fromCard && key === 'h' ? directionalTarget(active, [filter], key, true) : null);
  next?.focus();
}

const modalOpen = () => [...document.querySelectorAll('dialog[open], [aria-modal="true"]')]
  .some(dialog => dialog.getClientRects().length > 0);

function showMine() {
  if (!finding) return;
  finding = false;
  // Restore shelf order after promoting an exact name in the results.
  for (const { element } of cards) ui.drawings.append(element);
  update();
}

// Check before the wallet's Escape handler can dismiss its modal.
window.addEventListener('keydown', event => {
  if (event.key !== 'Escape' || event.defaultPrevented || event.repeat || event.isComposing ||
      event.altKey || event.ctrlKey || event.metaKey || event.shiftKey || modalOpen()) return;
  const active = document.activeElement;
  if (finding && active === query) {
    event.preventDefault();
    (ui.drawings.querySelector('li:not([hidden])') ?? find).focus();
    return;
  }
  if (active?.parentElement === ui.drawings) {
    event.preventDefault();
    activeFilter().focus();
    return;
  }
  if (finding && !active?.closest('input, textarea, select')) {
    event.preventDefault();
    showMine();
    const previous = returnFocus?.isConnected && !returnFocus.hidden && !returnFocus.disabled ? returnFocus : mine;
    previous.focus();
    return;
  }
  if (active?.isContentEditable || active?.closest('input, textarea, select')) return;
  event.preventDefault();
  location.assign(document.querySelector('#vimmers-name a').href);
}, { capture: true });

document.addEventListener('keydown', event => {
  if (event.defaultPrevented || event.repeat || event.isComposing ||
      event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;

  const active = document.activeElement;
  if (active?.isContentEditable || active?.closest('input, textarea, select')) return;

  if (modalOpen()) return;
  if (event.key === '/' || (active === find && event.key === 'Enter')) {
    event.preventDefault();
    enterFind(active, true);
    return;
  }
  if (isDirectionKey(event.key)) {
    event.preventDefault();
    navigateGallery(event.key, active);
    return;
  }
  if (active === find) return;

  let button;
  switch (event.key) {
    case 'Enter':
      if (active?.parentElement === ui.drawings) {
        event.preventDefault();
        active.click();
        return;
      }
      if (active !== document.body && active !== mine) return;
      // Enter here belongs to the wallet shortcut, not native filter activation.
      event.preventDefault();
      if (!account) button = walletButton;
      break;
    case 'Backspace':
    case 'Delete':
      if (account && !ui.drawings.contains(active)) button = walletButton;
      break;
  }
  if (!button || button.disabled || button.hidden) return;
  event.preventDefault();
  button.click();
});

const wrongNetwork = network => `Wrong network. Select a ${networkName(network)} account in your wallet, then reconnect.`;

function updateWalletButton(network) {
  const opening = openingWallet && !account;
  walletButton.textContent = account ? 'Reset' : opening ? 'Opening…' : 'Connect';
  if (account) walletButton.setAttribute('aria-label', 'Reset wallet connection');
  else walletButton.removeAttribute('aria-label');
  if (opening) walletButton.setAttribute('aria-busy', 'true');
  else walletButton.removeAttribute('aria-busy');
  walletButton.title = account ? 'Disconnect wallet' : opening ? '' : `Connect TON ${networkName(network)} wallet`;
}

function setAccount(next, network) {
  account = next;
  composingOffer = false;
  offerNote.textContent = '';
  clearOfferAmount();
  updateOffer();
  const address = !offerDemo && account?.key ? shortWallet(account.address) : '';
  document.body.toggleAttribute('data-wallet-connected', !!address);
  for (const element of [ui['mobile-address'], ui['desktop-address']]) {
    element.textContent = address;
    element.hidden = !address;
  }
  updateWalletButton(network);
  walletNote.textContent = account?.wrongNetwork ? wrongNetwork(network)
    : account?.invalid ? 'Wallet address or network unavailable.' : '';
  update();
}

async function enableWallet(backend, network) {
  setAccount(null, network);
  const failed = error => {
    switch (error?.name) {
      case 'WalletWrongNetworkError':
        walletNote.textContent = wrongNetwork(network);
        break;
      case 'UserRejectsError':
        walletNote.textContent = 'Connection canceled in the wallet. You can try again.';
        break;
      case 'WalletTransportError':
        walletNote.textContent = 'Could not communicate with the wallet. Check your internet connection and try again.';
        break;
      case 'ManifestNotFoundError':
      case 'ManifestContentErrorError':
        walletNote.textContent = 'The wallet could not read Vimmer’s connection information. Reload the page and try again.';
        break;
      default:
        walletNote.textContent = 'Could not update the wallet connection. Try again.';
    }
  };
  const initialize = async () => {
    wallet = await backend.createWallet(next => setAccount(next, network), failed);
  };
  // Only start TON Connect on entry when it has a saved connection to restore.
  if (backend.hasWalletSession()) {
    try { await initialize(); }
    catch (error) { failed(error); }
  }
  walletButton.disabled = false;
  walletButton.addEventListener('click', async () => {
    walletButton.disabled = true;
    openingWallet = !account;
    if (openingWallet) walletNote.textContent = '';
    updateWalletButton(network);
    try {
      if (!wallet) {
        await initialize();
        if (account) return;
      }
      if (account) await wallet.disconnect();
      else await wallet.open();
    } catch (error) {
      failed(error);
    } finally {
      openingWallet = false;
      updateWalletButton(network);
      walletButton.disabled = false;
    }
  });
}

async function start() {
  if (mode !== 'live') {
    walletButton.hidden = !mock || offerDemo;
    [
      { handle: 'vimmy', sourceUrl: '/assets/vimmy.vms' },
      { handle: 'a small diamond', source: 'a(kl)a(jl)a(hj)a(hk)' },
      { handle: 'two rooms', source: "galkahj'gdlgalkahjg" },
    ].forEach((item, index) => {
      const ownerKey = studioProfiles[index].key;
      card(mock ? { ...item, id: ownerKey, ownerKey } : item);
    });
    update();
    if (offerDemo) {
      const profile = document.getElementById('offer-profile');
      for (const { key, address } of studioProfiles) profile.add(new Option(address, key));
      const switchProfile = () => setAccount(studioProfiles.find(({ key }) => key === profile.value), 'testnet');
      profile.addEventListener('change', switchProfile);
      document.getElementById('offer-demo').hidden = false;
      switchProfile();
    } else if (mock) {
      try {
        const development = await import(moduleUrl);
        await enableWallet(development, development.network);
      } catch {
        walletNote.textContent = 'Could not load wallet connection. Reload to try again.';
      }
    }
    return;
  }
  status.textContent = 'Opening the archive…';
  try {
    const live = await import(moduleUrl);
    reader = live.reader;
    ui.contract.href = explorer(reader.address);
    ui['shelf-tools'].hidden = false;
    await Promise.all([enableWallet(live, reader.network), scan()]);
  } catch {
    status.textContent = 'Vimmers could not load. Reload to try again.';
  }
}

const incoming = receiveDrawing(canvasSite, ['vma']);
const mockMintsLoaded = loadMockMints().then(drawings => {
  for (const drawing of drawings) card({ ...drawing, mockMint: true });
  if (drawings.length) update();
}).catch(() => { /* An unavailable local store must not prevent browsing. */ });

async function openDraft() {
  const drawing = await incoming;
  if (!drawing) return;
  const draft = document.getElementById('drawing-draft');
  const picture = document.getElementById('draft-picture');
  const note = document.getElementById('draft-note');
  const form = document.getElementById('draft-mint');
  const input = form.elements.namedItem('drawing-name');
  const continueButton = form.querySelector('button[type=submit]');
  const bytes = new Uint8Array(drawing.data);
  bindBackdropDismiss(draft, () => draft.close());
  draft.showModal();
  try {
    const svg = drawingSvg('Preview of drawing draft');
    const dimensions = await renderDraftPreview(svg, bytes);
    if (!draft.open) return;
    picture.replaceChildren(svg, drawingSizeLabel(dimensions));
    picture.hidden = form.hidden = false;
  } catch {
    note.textContent = 'Could not open this drawing draft.';
    return;
  }

  let enteredWithI = false;
  function editName(fromShortcut = false) {
    if (input.disabled) return;
    enteredWithI = fromShortcut;
    input.readOnly = false;
    input.focus();
  }
  function finishName() {
    input.readOnly = true;
    enteredWithI = false;
  }
  function finishNameAndFocus() {
    finishName();
    (continueButton.disabled ? input : continueButton).focus();
  }
  bindPointerFocus(draft, 'button, #draft-name-input', canHoverFocus);
  input.addEventListener('blur', finishName);
  input.addEventListener('click', () => { if (input.readOnly) editName(); });
  draft.addEventListener('click', event => {
    const button = event.target.closest('button');
    if (button && !button.disabled) button.focus();
    else if (!form.hidden && !input.disabled && picture.contains(event.target)) {
      finishNameAndFocus();
    }
  });
  draft.addEventListener('keydown', event => {
    if (event.defaultPrevented || event.isComposing || event.shiftKey ||
        event.metaKey || event.ctrlKey || event.altKey) return;
    const active = document.activeElement;
    if (active === input && !input.readOnly) {
      if (event.key === 'i') {
        // A held shortcut must not spill its repeats into the newly focused field.
        if (event.repeat && enteredWithI) event.preventDefault();
        else enteredWithI = false;
      }
      // Finishing name entry is separate from minting or closing the draft.
      if (event.key === 'Escape' || event.key === 'Enter') {
        event.preventDefault();
        if (!event.repeat) finishNameAndFocus();
      }
      return;
    }
    if (event.repeat && (event.key === 'Enter' || event.key === 'Escape')) event.preventDefault();
    if (form.hidden) return;
    if (!input.disabled && (event.key === 'i' || (active === input && event.key === 'Enter'))) {
      event.preventDefault();
      if (!event.repeat) editName(event.key === 'i');
      return;
    }
    if (!isDirectionKey(event.key)) return;
    event.preventDefault();
    if (!event.repeat && (active === input || active === continueButton)) {
      directionalTarget(active, [input, continueButton], event.key)?.focus();
    }
  });

  input.addEventListener('input', () => { continueButton.disabled = !input.value.trim(); });
  form.addEventListener('submit', async event => {
    event.preventDefault();
    const handle = input.value.trim();
    if (continueButton.disabled || !handle) return;
    const record = { handle, bytes };
    if (mock && walletKey()) Object.assign(record, { id: crypto.randomUUID(), ownerKey: walletKey() });
    continueButton.disabled = input.disabled = true;
    try {
      await mockMintsLoaded;
      await saveMockMint(record);
      card({ ...record, mockMint: true });
      update();
      draft.close();
    } catch {
      note.textContent = 'Could not save this drawing on this device. Try again.';
      continueButton.disabled = input.disabled = false;
    }
  });
  editName();
}

void openDraft();
void start();
