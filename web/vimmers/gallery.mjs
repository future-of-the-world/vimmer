import { renderVmaPreview, renderDraftPreview, validateMintVma } from '../vimmer-preview-core.mjs';
import { bindPointerFocus } from '../pointer-focus.mjs';
import { bindBackdropDismiss, drawingSizeLabel } from '../drawing-dialog.mjs';
import { canvasSite, receiveDrawing, sendDrawing } from '../drawing-handoff.mjs';
import { deleteDraft, loadDrafts, renameDraft, reserveRetry, saveDraft, saveMint } from './draft-store.mjs';

// Old mock links carried an optional build marker. Leave other gallery URLs alone.
const galleryUrl = new URL(location.href);
if (galleryUrl.searchParams.has('offers', 'demo')) {
  galleryUrl.searchParams.delete('offers', 'demo');
  galleryUrl.searchParams.delete('v');
  history.replaceState(history.state, '', galleryUrl);
}

const ui = Object.fromEntries(['mobile-address', 'desktop-address', 'wallet-button', 'wallet-note', 'my-items',
  'shelf-status', 'drawings', 'more'].map(id => [id, document.getElementById(id)]));
const walletButton = ui['wallet-button'];
const walletNote = ui['wallet-note'];
const walletWidget = document.getElementById('tc-widget-root');
const mine = ui['my-items'];
const find = document.getElementById('find-items');
const prompt = document.getElementById('find-prompt');
const query = document.getElementById('find-name');
let finding = false, returnFocus;
const status = ui['shelf-status'];
const { mode, tonModule: moduleUrl } = document.body.dataset;
const hoverFocus = matchMedia('(any-hover: hover) and (any-pointer: fine)');
const canHoverFocus = () => hoverFocus.matches && !document.documentElement.hasAttribute('data-phone');
const cards = [];
const draftCards = new Set();
let draftsLoading = true;
let reader, mintBudget, wallet, account, walletReady = false, openingWallet = false, archiveFailed = false;
let changeWallet;
let accountEpoch = 0, hasConnected = false, syncDraft = () => {};
const localDrawings = new Map();
let collection;
const collectionKey = () => collection && collection.network + ':' + collection.address;
let cursor = -1n, pending = 0, done = false, busy = false, refreshQueued = false, scanError;
const networkName = network => network === 'testnet' ? 'Testnet' : 'Mainnet';
const explorer = address => `https://${collection.network === 'testnet' ? 'testnet.' : ''}tonviewer.com/${encodeURIComponent(address)}`;
const shortWallet = address => `${address.slice(0, 4)}...${address.slice(-4)}`;
const walletKey = () => account?.key;
const tonNumber = nano => {
  const fraction = (nano % 1_000_000_000n).toString().padStart(9, '0').replace(/0+$/, '');
  return `${nano / 1_000_000_000n}${fraction ? `.${fraction}` : ''}`;
};
const tonAmount = nano => `${tonNumber(nano)} TON`;
const owns = item => !!walletKey() && item.ownerKey === walletKey();

function node(tag, text, cls) {
  const element = document.createElement(tag);
  if (text) element.textContent = text;
  if (cls) element.className = cls;
  return element;
}

function drawingSvg(label) {
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  svg.setAttribute('role', 'img');
  svg.setAttribute('aria-label', label);
  return svg;
}

function preview(item, ready = () => {}) {
  const stage = node('div', '', 'vimmers-stage');
  const picture = drawingSvg(`Preview of ${item.handle}`);
  stage.append(picture);
  (async () => {
    try {
      const dimensions = await renderVmaPreview(picture, item.bytes);
      stage.append(drawingSizeLabel(dimensions));
      ready(dimensions);
    } catch {
      picture.setAttribute('hidden', '');
      stage.append(node('span', 'Preview unavailable'));
      ready(null);
    }
  })();
  return stage;
}

const detail = document.getElementById('drawing-detail');
const detailPicture = document.getElementById('detail-picture');
const drawNote = document.getElementById('draw-note');
const detailTon = document.getElementById('detail-ton');
let detailItem, launchToken;
const offersButton = document.getElementById('offers');
const offerPanel = document.getElementById('drawing-offers');
const offerList = document.getElementById('offer-list');
const offerNote = document.getElementById('offer-note');
const offerReview = document.getElementById('offer-review');
const offerForm = document.getElementById('offer-form');
const offerAmount = document.getElementById('offer-amount');
const offerMore = document.getElementById('offer-more');
const offerSend = document.getElementById('offer-send');
const tradeStatus = document.getElementById('trade-status');
let marketView, tradeWorking = false;

function showTradeStatus(text) {
  tradeStatus.hidden = !text;
  tradeStatus.textContent = text;
}

function offerQuote(view, quote, text = '') {
  view.quote = quote;
  offerReview.textContent = text;
  offerSend.hidden = !quote;
  offerSend.disabled = tradeWorking;
}

function isMarketView(view) {
  return view === marketView && detail.open && !offerPanel.hidden && accountEpoch === view.accountEpoch;
}

function resetMarket() {
  marketView = null;
  offerPanel.hidden = true;
  offersButton.setAttribute('aria-expanded', 'false');
}

function renderOffer(row, view) {
  const { item, market } = view;
  const mine = row.buyerKey === walletKey();
  const active = row.epoch === market.epoch;
  const owned = market.ownerKey === walletKey();
  if (!mine && !(active && owned)) return;
  const li = node('li');
  li.append(node('span', `${mine ? 'Your offer' : shortWallet(row.buyer)}: ${tonAmount(row.price)}${active ? '' : ' (previous owner; refundable)'}`));
  if (mine || (owned && active)) {
    const button = node('button', mine ? 'Review cancellation' : 'Review acceptance');
    button.type = 'button';
    button.addEventListener('click', () => {
      if (!isMarketView(view) || tradeWorking) return;
      view.edit = {};
      const accept = !mine;
      const text = accept
        ? `Sell ${item.handle} for ${tonAmount(row.price)}? You receive ${tonAmount(row.price - row.saleFee)} after the sale fee. Your wallet also attaches execution funding.`
        : `Cancel your offer and request a refund of ${tonAmount(row.price)}? The placement fee is not refunded. Your wallet also attaches execution funding.`;
      offerQuote(view, { type:accept ? 'accept' : 'cancel', key:row.key, epoch:row.epoch,
        message:reader.prepareOfferAction(item,row.key,accept) }, text);
      offerSend.focus();
    });
    li.append(button);
  }
  offerList.append(li);
}

async function moreOffers(view) {
  if (!isMarketView(view) || view.busy || view.done) return;
  view.busy = true;
  offerMore.disabled = true;
  try {
    if (!view.market) {
      const current = await reader.market(view.item);
      if (!isMarketView(view)) return;
      view.market = current;
      card({ ...view.item, ownerKey: current.ownerKey, owner: current.owner });
      update();
      if (walletKey() && !owns(view.item)) offerForm.hidden = false;
    }
    const page = await reader.offerPage(view.item,view.cursor);
    if (!isMarketView(view)) return;
    page.offers.forEach(row => renderOffer(row,view));
    ({cursor:view.cursor,done:view.done} = page);
    offerNote.textContent = walletKey()
      ? offerList.childElementCount ? '' : view.done ? 'No offers for this wallet on this drawing.' : 'No matching offers on this page.'
      : 'Connect a testnet wallet to place or manage offers.';
    offerMore.hidden = view.done;
    offerMore.textContent = 'Read more offers';
  } catch {
    if (!isMarketView(view)) return;
    offerNote.textContent = 'Could not read offers from testnet.';
    offerMore.hidden = false;
    offerMore.textContent = 'Retry offer read';
  } finally {
    view.busy = false;
    if (isMarketView(view)) offerMore.disabled = false;
  }
}

offersButton.addEventListener('click', () => {
  if (!offerPanel.hidden) { resetMarket(); return; }
  if (!detailItem || !reader) return;
  const view = marketView = {item:detailItem,accountEpoch,cursor:-1n};
  offerPanel.hidden = false;
  offersButton.setAttribute('aria-expanded','true');
  offerNote.textContent = '';
  offerList.replaceChildren();
  offerAmount.value = '';
  offerForm.hidden = offerMore.hidden = true;
  offerQuote(view,null);
  if (!walletKey()) {
    offerNote.textContent = 'Connect a testnet wallet to place or manage offers.';
    return;
  }
  void moreOffers(view);
});
offerMore.addEventListener('click', () => { if (marketView) void moreOffers(marketView); });
offerAmount.addEventListener('input', () => {
  if (!marketView) return;
  marketView.edit = {};
  offerQuote(marketView,null);
});
offerForm.addEventListener('submit', async event => {
  event.preventDefault();
  const view = marketView, payer = walletKey();
  if (!view || !payer || tradeWorking) return;
  const text = offerAmount.value.trim();
  if (!/^\d+(?:\.\d{1,9})?$/.test(text)) { offerQuote(view,null,'Enter TON with up to 9 decimal places.'); return; }
  const [whole,fraction=''] = text.split('.');
  const price = BigInt(whole)*1_000_000_000n + BigInt(fraction.padEnd(9,'0'));
  const edit = view.edit = {};
  offerQuote(view,null,'Checking price and fees on testnet…');
  const current = () => isMarketView(view) && view.edit === edit;
  try {
    const quote = await reader.prepareOffer(view.item,payer,price);
    if (!current()) return;
    offerQuote(view,{type:'place',...quote}, `Escrow ${tonAmount(price)}; placement fee ${tonAmount(quote.placementFee)}. ` +
      `Attach ${tonAmount(quote.allowance)} for execution and storage (including ${tonAmount(quote.storage)} for item storage). ` +
      `On sale, ${tonAmount(quote.saleFee)} is deducted from the seller’s proceeds. Unused execution funding is returned. ` +
      'Active until accepted or canceled; an ownership change makes it refundable.');
    offerSend.focus();
  } catch (error) {
    if (current()) offerQuote(view,null,error.message);
  }
});
offerSend.addEventListener('click', async () => {
  const view = marketView, quote = view?.quote, payer = walletKey();
  if (!quote || !payer || !wallet || tradeWorking || !isMarketView(view)) return;
  tradeWorking = true;
  const sameAccount = () => accountEpoch === view.accountEpoch;
  let requested = false;
  try {
    detail.close();
    const response = wallet.send(quote.message,payer);
    requested = true;
    showTradeStatus('Review the offer transaction in your wallet.');
    await response;
    if (!sameAccount()) return;
    showTradeStatus('Wallet submitted the offer transaction. Waiting for testnet…');
    const until = Date.now() + 120_000;
    while (sameAccount() && Date.now() < until) {
      try {
        const offer = await reader.getOffer(view.item,quote.key);
        if (!sameAccount()) return;
        if (quote.type === 'place' && offer?.buyerKey === payer) {
          showTradeStatus('Offer recorded on TON testnet.');
          return;
        }
        if (quote.type !== 'place' && !offer) {
          const market = await reader.market(view.item);
          if (!sameAccount()) return;
          const accepted = market.lastSale === quote.key;
          showTradeStatus(accepted ? 'Sale confirmed on TON testnet.'
            : quote.type === 'cancel' && market.epoch === quote.epoch ? 'Cancellation confirmed on TON testnet.'
            : 'Offer no longer open. Check wallet history for settlement.');
          card({ ...view.item, ownerKey: market.ownerKey, owner: market.owner });
          update();
          return;
        }
      } catch { /* RPC failure does not establish a transaction result. */ }
      await new Promise(resolve => setTimeout(resolve,3000));
    }
    if (sameAccount()) showTradeStatus('Offer transaction not confirmed yet. Check wallet history before trying again.');
  } catch (error) {
    if (sameAccount()) showTradeStatus(error?.name === 'UserRejectsError' ? 'Offer transaction canceled in the wallet.'
      : requested ? 'Could not verify offer submission. Check wallet history before trying again.' : error.message);
  } finally {
    tradeWorking = false;
    if (marketView) offerSend.disabled = false;
  }
});

function bindPreview(picture, launch) {
  picture.addEventListener('keydown', event => {
    if (!['Enter', ' '].includes(event.key) || event.isComposing ||
        event.ctrlKey || event.altKey || event.shiftKey || event.metaKey) return;
    event.preventDefault();
    if (!event.repeat) picture.click();
  });
  picture.addEventListener('click', () => {
    if (picture.getAttribute('aria-disabled') !== 'true') launch();
  });
}

bindPointerFocus(detail, '.canvas-preview, .detail-actions button, #detail-ton', canHoverFocus);
detail.addEventListener('keydown', event => {
  if (event.defaultPrevented || event.isComposing || event.ctrlKey || event.altKey ||
      event.shiftKey || event.metaKey || !['j','k'].includes(event.key)) return;
  const actions = [detailTon, detailPicture, offersButton];
  const index = actions.indexOf(event.target);
  if (index < 0) return;
  event.preventDefault();
  actions[index + (event.key === 'j' ? 1 : -1)]?.focus();
});
bindBackdropDismiss(detail, () => detail.close(), detail.querySelector('.drawing-card'));
detail.addEventListener('close', () => {
  launchToken = detailItem = null;
  resetMarket();
  detailPicture.replaceChildren();
});

bindPreview(detailPicture, async () => {
  if (!detailItem || launchToken) return;
  const item = detailItem, token = launchToken = {};
  try {
    await sendDrawing(new URL('/canvas?from=vimmers', canvasSite), async () => ({
      kind: 'vma', data: item.bytes.slice().buffer,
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

function drawingCard(item, activate = () => openDetail(item)) {
  const li = node('li');
  li.tabIndex = 0;
  li.setAttribute('aria-label', item.handle);
  li.setAttribute('aria-haspopup', 'dialog');
  const info = node('div', '', 'vimmers-info');
  const mark = node('span', '', 'drawing-mark');
  mark.hidden = true;
  const heading = node('h3', item.handle);
  info.append(heading, mark);
  li.append(preview(item), info);
  li.addEventListener('click', () => {
    if (modalOpen()) return;
    li.focus({ preventScroll: true }); // Native dialog restores this card on close.
    activate();
  });
  return { element: li, item, mark, heading };
}

function openDetail(item) {
  detailItem = item;
  drawNote.textContent = '';
  detailTon.href = explorer(item.address);
  offersButton.disabled = !reader || item.cached;
  detailPicture.setAttribute('aria-disabled', 'true');
  document.getElementById('detail-name').textContent = item.handle;
  const stage = preview(item, dimensions => {
    if (detailPicture.firstChild !== stage) return;
    detailPicture.setAttribute('aria-disabled', String(!dimensions));
  });
  detailPicture.replaceChildren(stage);
  detail.showModal();
  detailPicture.focus({ preventScroll: true });
}

function card(item) {
  const local = localDrawings.get(item.id);
  if (local) {
    local.confirm(item);
    return;
  }
  const existing = cards.find(entry => entry.item.id === item.id);
  if (existing) {
    Object.assign(existing.item, item);
    return;
  }
  const entry = drawingCard(item);
  cards.push(entry);
  ui.drawings.append(entry.element);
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
}

function update() {
  syncFilters();
  for (const { element } of draftCards) element.hidden = finding;
  if (!reader) {
    for (const entry of cards) entry.element.hidden = finding || !owns(entry.item);
    return;
  }
  if (!finding) return renderShelf();

  const nameQuery = query.value.trim();
  const prefix = nameQuery.toLowerCase();
  let first, exact;
  for (const entry of cards) {
    const { element, item } = entry;
    const name = item.handle.toLowerCase();
    element.hidden = !prefix || !name.startsWith(prefix);
    markCard(entry, owns(item) ? 'YOURS' : '');
    if (!element.hidden) first ??= element;
    if (name === prefix) exact ??= element;
  }
  if (exact && ui.drawings.firstElementChild !== exact) ui.drawings.prepend(exact);
  status.textContent = scanError ? `Could not read Vimmers. ${scanError}`
    : !busy && prefix && !first ? `No names start with ${nameQuery}${!done ? ' on pages scanned' : ''}` : '';
  ui.more.hidden = busy || done;
  ui.more.textContent = scanError ? 'Retry page' : 'Scan next page ↓';
}

function renderShelf() {
  const { more } = ui;
  const walletKey = account?.key;
  let hasOwnedDrawing = false;
  for (const entry of cards) {
    entry.element.hidden = !owns(entry.item);
    markCard(entry, '');
    if (!entry.element.hidden) hasOwnedDrawing = true;
  }
  more.hidden = busy || done || !walletKey;
  more.textContent = scanError ? 'Retry page' : 'Scan next page ↓';
  const skipped = pending ? ` ${pending} pending ${pending === 1 ? 'claim' : 'claims'} skipped.` : '';
  if (!walletKey || busy) status.textContent = '';
  else if (scanError) status.textContent = `Could not read Vimmers. ${scanError}`;
  else if (done && !hasOwnedDrawing && !draftsLoading && !draftCards.size) {
    status.textContent = `No drawings found for this wallet.${skipped}`;
  } else status.textContent = skipped.trimStart();
}

async function scan(refresh = false) {
  if (!reader || (done && !refresh)) return;
  if (busy) {
    refreshQueued ||= refresh;
    return;
  }
  if (refresh) {
    cursor = -1n;
    pending = 0;
    done = false;
    for (let i = cards.length - 1; i >= 0; i--) {
      if (localDrawings.has(cards[i].item.id)) continue;
      cards[i].element.remove();
      cards.splice(i, 1);
    }
  }
  const firstPage = cursor === -1n;
  let pageIds;
  scanError = undefined;
  busy = true;
  update();
  try {
    const page = await reader.page(cursor);
    pageIds = new Set(page.items.map(item => item.id));
    page.items.forEach(card);
    ({ cursor, done } = page);
    pending += page.pending;
  } catch (error) {
    scanError = error instanceof Error ? error.message : 'TON RPC unavailable.';
  }
  busy = false;
  if (refreshQueued) {
    refreshQueued = false;
    return scan(true);
  }
  update();
  if (firstPage) {
    // Older drawings may not appear on the first archive page.
    await restored;
    for (const [id, local] of localDrawings) {
      if (!pageIds?.has(id) && local.needsRead()) await local.check();
    }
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

const activeFilter = () => finding ? find : mine;
function navigateDrawings(key, active) {
  const visible = [...ui.drawings.children].filter(card => !card.hidden);
  const index = visible.indexOf(active);
  const filter = activeFilter();
  if (index < 0) {
    if (key !== 'l' || (active !== document.body && active !== mine)) return false;
    (visible[0] ?? filter).focus();
    return true;
  }

  // Follow the rendered grid, including after a resize or an ownership filter.
  const nextRow = visible.findIndex(card => card.offsetTop !== visible[0].offsetTop);
  const columns = nextRow < 0 ? visible.length : nextRow;
  const column = index % columns;
  let next;
  switch (key) {
    case 'h': next = column ? visible[index - 1] : filter; break;
    case 'l': if (column + 1 < columns) next = visible[index + 1]; break;
    case 'j': next = visible[index + columns]; break;
    case 'k': next = finding && index < columns ? query : visible[index - columns]; break;
  }
  next?.focus();
  return true;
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
  if (event.key === '/' || (active === find && ['l', 'Enter'].includes(event.key))) {
    event.preventDefault();
    enterFind(active, true);
    return;
  }
  if ((event.key === 'j' && (active === mine || active === document.body)) ||
      (event.key === 'k' && active === find)) {
    event.preventDefault();
    (event.key === 'j' ? find : mine).focus();
    return;
  }
  if (!['h', 'j', 'k', 'l', 'Enter', 'Backspace', 'Delete'].includes(event.key)) return;
  if (active === find) return;

  if ('hjkl'.includes(event.key) && navigateDrawings(event.key, active)) {
    event.preventDefault();
    return;
  }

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
  const changed = walletKey() !== next?.key;
  if (changed) {
    accountEpoch++;
    showTradeStatus('');
    if (detail.open) detail.close();
  }
  account = next;
  const address = account?.key ? shortWallet(account.address) : '';
  document.body.toggleAttribute('data-wallet-connected', !!address);
  for (const element of [ui['mobile-address'], ui['desktop-address']]) {
    element.textContent = address;
    element.title = address ? account.address : '';
    element.hidden = !address;
  }
  updateWalletButton(network);
  walletNote.textContent = account?.wrongNetwork ? wrongNetwork(network)
    : account?.invalid ? 'Wallet address or network unavailable.' : '';
  syncDraft();
  if (changed && walletKey() && hasConnected) void scan(true);
  else update();
  hasConnected ||= !!walletKey();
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
    syncDraft();
  };
  const initialize = async () => {
    wallet = await backend.createWallet(next => setAccount(next, network), failed);
  };
  // Only start TON Connect on entry when it has a saved connection to restore.
  if (backend.hasWalletSession()) {
    try { await initialize(); }
    catch (error) { failed(error); }
  }
  changeWallet = async (reconnect = false) => {
    if (walletButton.disabled) return;
    walletButton.disabled = true;
    openingWallet = reconnect || !account;
    if (openingWallet) {
      walletNote.textContent = '';
      syncDraft();
    }
    updateWalletButton(network);
    try {
      if (!wallet) {
        await initialize();
        if (account) return;
      }
      if (account) await wallet.disconnect();
      if (openingWallet) await wallet.open();
    } catch (error) {
      failed(error);
    } finally {
      if (openingWallet) {
        openingWallet = false;
        syncDraft();
      }
      updateWalletButton(network);
      walletButton.disabled = false;
    }
  };
  walletButton.addEventListener('click', () => changeWallet());
  walletReady = true;
  walletButton.disabled = false;
  syncDraft();
}

async function start() {
  if (mode !== 'live') {
    walletButton.hidden = true;
    status.textContent = 'TON testnet is not configured in this build.';
    return;
  }
  try {
    const live = await import(moduleUrl);
    collection = live.reader;
    for (const local of localDrawings.values()) local.restore();
    // TON Connect only needs the configured network. Archive validation guards
    // chain actions, not the wallet connection or the local editor.
    const openArchive = async () => {
      await live.reader.verifyProtocol();
      ({ reader, mintBudget } = live);
      for (const local of localDrawings.values()) local.resume();
      syncDraft();
      await scan();
    };
    await Promise.all([enableWallet(live, live.reader.network), openArchive()]);
  } catch (error) {
    archiveFailed = true;
    status.textContent = `Vimmers could not load. ${error.message}`;
    syncDraft();
  }
}

document.addEventListener('visibilitychange', () => {
  if (!document.hidden) for (const local of localDrawings.values()) local.resume();
});

const walletExpiry = () => Math.floor(Date.now() / 1000) + 300;
const expired = mint => Date.now() >= mint.validUntil * 1000;
const preflightErrors = new Set(['WalletNotConnectedError', 'WalletNotInjectedError',
  'WalletWrongNetworkError', 'WalletNotSupportFeatureError']);

async function drawingId(bytes) {
  const digest = new Uint8Array(await crypto.subtle.digest('SHA-256', bytes));
  return Array.from(digest, byte => byte.toString(16).padStart(2, '0')).join('');
}

// The storage key belongs to a local edit. The content hash identifies the
// drawing across handoffs, the public archive and individual claim reads.
async function addDraft(record, fresh = false) {
  const id = await drawingId(record.bytes);
  const known = localDrawings.get(id);
  if (known) {
    if (fresh) known.open();
    return;
  }
  let editor, entry, item, reading, polling;
  const local = { open, confirm, check, restore, resume, state: 'DRAFT', setState,
    needsRead: () => !polling && (!!item || (!done && local.state === 'DRAFT')),
  };
  localDrawings.set(id, local);

  function open() {
    if (item) return openDetail(item);
    (editor ??= createDraftEditor(record, fresh, shelve, unshelve, local)).show();
  }
  function shelve(focus = false) {
    if (item) return;
    const handle = record.handle.trim() || 'Untitled draft';
    if (!entry) {
      entry = drawingCard({ handle, bytes: record.bytes }, open);
      draftCards.add(entry);
      ui.drawings.prepend(entry.element);
    }
    markCard(entry, local.state);
    rename(handle);
    if (focus && !modalOpen()) {
      if (finding) showMine();
      else update();
      entry.element.focus();
    } else update();
  }
  function rename(handle) {
    entry.heading.textContent = handle;
    entry.element.setAttribute('aria-label', handle);
    entry.element.querySelector('svg')?.setAttribute('aria-label', 'Preview of ' + handle);
  }
  function unshelve() {
    localDrawings.delete(id);
    if (!entry) return;
    entry.element.remove();
    draftCards.delete(entry);
    update();
  }
  function remember(mint) {
    record.mint = mint;
    const write = () => saveMint(record.id, mint);
    if (editor) editor.enqueue(write);
    else void write().catch(() => { /* Keep the in-memory state when storage is disabled. */ });
  }
  function setState(state, attempt = record.mint) {
    if (item || localDrawings.get(id) !== local) return;
    clearTimeout(polling);
    polling = undefined;
    local.state = state;
    remember(state === 'DRAFT' ? null : { ...attempt, collection: collectionKey(), state });
    if (entry) markCard(entry, state);
    editor?.sync();
    resume();
  }
  function confirm(next) {
    if (next.id !== id || localDrawings.get(id) !== local) return;
    if (!item) {
      if (!entry) shelve();
      draftCards.delete(entry);
      cards.push(entry);
      item = Object.assign(entry.item, next);
      rename(item.handle);
      markCard(entry, '');
    } else {
      Object.assign(item, next);
      item.cached = false;
      if (detailItem === item) offersButton.disabled = false;
    }
    const { handle, ownerKey, address } = item;
    if (record.mint?.ownerKey !== ownerKey || record.mint?.address !== address ||
        record.mint?.collection !== collectionKey()) {
      remember({ collection: collectionKey(), handle, ownerKey, address });
    }
    clearTimeout(polling);
    polling = undefined;
    editor?.confirmed(item);
  }
  async function readClaim() {
    let result;
    try { result = await reader.confirmedMint(BigInt('0x' + id)); }
    catch { /* An RPC outage is not proof that a mint failed. */ }
    finally { reading = null; }
    if (result && localDrawings.get(id) === local) {
      confirm(result);
      update();
    }
  }
  function check() {
    if (reader) return reading ??= readClaim();
  }
  async function resume() {
    if (!reader || item || local.state === 'DRAFT' || document.hidden) return;
    clearTimeout(polling);
    const attempt = record.mint;
    await check();
    if (item || record.mint !== attempt || document.hidden) return;
    // Keep tracking slow confirmations, but back off after the wallet deadline.
    const slow = Date.now() >= attempt.validUntil * 1000 + 60_000;
    clearTimeout(polling);
    polling = setTimeout(resume, slow ? 30_000 : 3500);
  }
  function restore() {
    if (!collection || item) return;
    const existing = cards.find(card => card.item.id === id);
    if (existing) {
      cards.splice(cards.indexOf(existing), 1);
      entry = existing;
      confirm(existing.item);
      update();
      return;
    }
    const saved = record.mint;
    if (saved?.collection === collectionKey()) {
      if (saved.address) confirm({ ...saved, id, bytes: record.bytes, cached: true });
      else if (saved.state) {
        local.state = saved.state === 'APPROVING' ? 'PENDING' : saved.state;
        // Pre-expiry records have no timestamp. Wait one full wallet window,
        // once, rather than assuming a request just interrupted by reload expired.
        if (!saved.validUntil) remember({ ...saved, validUntil: walletExpiry(), submitted: saved.state === 'MINTING' });
      }
    }
    if (!item && entry) markCard(entry, local.state);
    editor?.sync();
    update();
    if (reader) resume();
  }

  restore();
  if (fresh) open();
  else if (!item) shelve();
}

function createDraftEditor(record, fresh, shelveDraft, removeDraftCard, local) {
  const draft = document.getElementById('draft-editor').content.firstElementChild.cloneNode(true);
  const picture = draft.querySelector('#draft-picture');
  const note = draft.querySelector('#draft-note');
  const storageNote = draft.querySelector('#draft-storage-note');
  const form = draft.querySelector('#draft-mint');
  const input = form.elements.namedItem('drawing-name');
  const continueButton = draft.querySelector('#draft-action');
  const discardButton = draft.querySelector('#discard-draft');
  const info = draft.querySelector('#mint-info');
  const switchWallet = draft.querySelector('#switch-wallet');
  switchWallet.addEventListener('click', () => changeWallet(true));
  const review = draft.querySelector('#review-mint');
  let expiryTimer;
  const canvasNote = draft.querySelector('#canvas-note');
  const { bytes } = record;
  let launching = false;
  picture.setAttribute('aria-disabled', 'true');
  bindPreview(picture, async () => {
    if (launching) return;
    launching = true;
    try {
      await sendDrawing(new URL('/canvas?from=vimmers', canvasSite), async () => ({
        kind: 'vma', data: bytes.slice().buffer,
      }));
      if (draft.open) dismissDraft();
    } catch {
      canvasNote.textContent = 'Could not open this drawing. Allow pop-ups and try again.';
    } finally {
      launching = false;
    }
  });
  const svg = drawingSvg('Preview of drawing draft');
  picture.replaceChildren(svg);
  input.value = record.handle;

  let saved = !fresh, saving = Promise.resolve(), discarding = false;
  function enqueue(write) {
    saving = saving.then(write).catch(() => {
      storageNote.textContent = 'Could not save this draft in this browser.';
    });
  }
  function persist() {
    if (discarding) return;
    enqueue(async () => {
      if (saved) await renameDraft(record.id, record.handle);
      else {
        await saveDraft(record);
        saved = true;
      }
      storageNote.textContent = '';
    });
  }

  const walletPicker = () => walletWidget.querySelector('[aria-modal="true"]:not([inert], [inert] *)');
  function showDraft() {
    // Only the active editor is in the document and receives wallet updates.
    document.body.append(draft);
    syncDraft = sync;
    sync();
    // The wallet picker must be inside the native dialog's top layer to be interactive.
    draft.append(walletWidget);
    walletObserver.observe(walletWidget, { childList: true, subtree: true, attributes: true, attributeFilter: ['inert'] });
    draft.showModal();
    scheduleExpiry();
    local.resume();
    if (input.disabled) picture.focus({ preventScroll: true });
    else editName(false, true);
    if (!previewStarted) {
      previewStarted = true;
      void preparePreview();
    }
  }
  function closeDraft() {
    clearTimeout(expiryTimer);
    draftEpoch++;
    walletObserver.disconnect();
    form.inert = false;
    syncDraft = () => {};
    document.body.append(walletWidget);
    draft.close();
    draft.remove();
  }
  function dismissDraft() {
    if (discarding) return;
    closeDraft();
    shelveDraft(true);
  }
  bindBackdropDismiss(draft, () => { if (!walletPicker()) dismissDraft(); });
  draft.addEventListener('cancel', event => {
    event.preventDefault();
    if (!walletPicker()) dismissDraft();
  });

  // Keep the draft controls out of the tab order while the SDK's picker is up.
  const walletObserver = new MutationObserver(() => {
    const picker = walletPicker();
    if (form.inert === !!picker) return;
    form.inert = !!picker;
    if (picker) {
      picker.tabIndex = -1;
      if (!picker.contains(document.activeElement)) picker.focus();
    } else restoreActionFocus();
  });

  function restoreActionFocus() {
    if (!draft.open || walletPicker() || form.inert) return;
    const active = document.activeElement;
    if (active !== document.body && active !== draft && draft.contains(active) &&
        !active.hidden && !active.disabled && !walletWidget.contains(active)) return;
    const action = [continueButton, review].find(button => !button.hidden && !button.disabled);
    (action ?? (input.disabled || working || openingWallet ? draft : input)).focus({ preventScroll: true });
  }

  let enteredWithI = false;
  function editName(fromShortcut = false, preventScroll = false) {
    if (input.disabled) return;
    enteredWithI = fromShortcut;
    input.readOnly = false;
    input.focus({ preventScroll });
  }
  function finishName() {
    input.readOnly = true;
    enteredWithI = false;
  }
  function finishNameAndFocus(fallback = input) {
    finishName();
    (continueButton.disabled ? fallback : continueButton).focus();
  }
  bindPointerFocus(draft, '.canvas-preview, #draft-mint button, #draft-name-input', canHoverFocus);
  input.addEventListener('blur', finishName);
  input.addEventListener('click', () => { if (input.readOnly) editName(); });
  draft.addEventListener('click', event => {
    const button = event.target.closest('button');
    if (button && form.contains(button) && !button.disabled) button.focus();
  });
  draft.addEventListener('keydown', event => {
    if (walletPicker()) {
      // Let the SDK handle Escape, but don't also trigger the native dialog's cancel.
      if (event.key === 'Escape') event.preventDefault();
      return;
    }
    if (event.key === 'Escape' && event.repeat) event.preventDefault();
    if (event.defaultPrevented || event.isComposing || event.shiftKey ||
        event.metaKey || event.ctrlKey || event.altKey) return;
    const active = document.activeElement;
    if (event.key === 'Escape' && active === input) {
      event.preventDefault();
      finishNameAndFocus(discardButton.disabled ? draft : discardButton);
      return;
    }
    if (active === input && !input.readOnly) {
      if (event.key === 'i') {
        // A held shortcut must not spill its repeats into the newly focused field.
        if (event.repeat && enteredWithI) event.preventDefault();
        else enteredWithI = false;
      }
      // Finishing name entry is separate from minting or closing the draft.
      if (event.key === 'Enter') {
        event.preventDefault();
        if (!event.repeat) finishNameAndFocus();
      }
      return;
    }
    if (event.repeat && event.key === 'Enter') event.preventDefault();
    if (!input.disabled && (event.key === 'i' || (active === input && event.key === 'Enter'))) {
      event.preventDefault();
      if (!event.repeat) editName(event.key === 'i');
      return;
    }
    const previous = event.key === 'k' || event.key === 'h';
    const next = event.key === 'j' || event.key === 'l';
    if (!previous && !next) return;
    event.preventDefault();
    if (event.repeat) return;
    const actions = [picture, input, continueButton, switchWallet, discardButton, review].filter(control => !control.disabled && !control.hidden);
    const index = actions.indexOf(active);
    if (index >= 0) actions[index + (previous ? -1 : 1)]?.focus();
    else if (active === draft) actions[0]?.focus();
  });

  let previewStarted = false, previewReady = false, previewFailed = false;
  let working = false;
  let deliveryNote;
  let quote, draftEpoch = 0;
  function scheduleExpiry() {
    clearTimeout(expiryTimer);
    const mint = record.mint;
    if (draft.open && local.state === 'PENDING' && !mint.submitted && !expired(mint)) {
      expiryTimer = setTimeout(sync, mint.validUntil * 1000 - Date.now());
    }
  }
  const controls = () => {
    const connected = !!walletKey();
    continueButton.type = connected ? 'submit' : 'button';
    continueButton.textContent = !connected ? 'Connect' : quote ? 'Open wallet' : 'Mint';
    const pending = local.state !== 'DRAFT';
    input.hidden = continueButton.hidden = discardButton.hidden = pending;
    switchWallet.hidden = pending || !connected;
    switchWallet.disabled = discarding || working || openingWallet;
    if (connected) switchWallet.textContent = 'Switch wallet · ' + shortWallet(account.address);
    const mint = record.mint;
    review.hidden = local.state !== 'PENDING' || mint.submitted || !expired(mint);
    review.disabled = review.hidden || !reader || working || !walletReady || openingWallet ||
      !previewReady || (connected && !!mint.payer && mint.payer !== walletKey());
    review.textContent = working ? 'Checking…' : !connected ? 'Connect' : quote ? 'Open wallet' : 'Review mint';
    scheduleExpiry();
    info.hidden = !pending;
    info.querySelector('strong').textContent = record.handle;
    const status = info.querySelector('span');
    status.textContent = { MINTING: 'Minting', PENDING: 'Checking TON' }[local.state] ?? '';
    status.hidden = !status.textContent;
    continueButton.disabled = discarding || !walletReady || openingWallet || working || pending || previewFailed ||
      (connected && (!previewReady || archiveFailed || !reader || !input.value.trim()));
    discardButton.disabled = input.disabled = discarding || pending;
    restoreActionFocus();
  };
  const showDraftReadiness = () => {
    if (local.state !== 'DRAFT') {
      note.textContent = {
        APPROVING: deliveryNote,
        MINTING: 'Waiting for TON confirmation.',
        PENDING: pendingNote(),
      }[local.state];
      return;
    }
    if (working) return;
    note.textContent = previewFailed ? 'Could not open this drawing draft.'
      : !walletKey() ? walletNote.textContent : '';
  };
  function pendingNote() {
    const mint = record.mint;
    if (mint.submitted) return 'Waiting for TON confirmation.';
    if (!expired(mint)) return 'Checking TON automatically. You can close this window.';
    if (walletKey() && mint.payer && mint.payer !== walletKey()) return 'Reconnect the wallet used for this mint.';
    return 'No confirmation yet. Check your wallet history. Only start a new mint if you didn’t approve the previous request.';
  }
  function sync() {
    draftEpoch++;
    quote = undefined;
    controls();
    showDraftReadiness();
  }
  continueButton.addEventListener('click', () => {
    if (continueButton.type !== 'button' || walletButton.disabled) return;
    walletButton.click();
  });
  discardButton.addEventListener('click', async () => {
    if (discarding) return;
    discarding = true;
    controls();
    // Complete queued name and preview saves before deleting the record.
    await saving;
    try {
      if (saved) await deleteDraft(record.id);
    } catch {
      storageNote.textContent = 'Could not discard this draft. Try again.';
      discarding = false;
      controls();
      discardButton.focus();
      return;
    }
    closeDraft();
    removeDraftCard();
    mine.focus();
  });
  input.addEventListener('input', () => {
    record.handle = input.value;
    sync();
    if (previewReady) persist();
  });
  function showQuote(prepared) {
    const total = BigInt(prepared.message.amount);
    const breakdown = node('dl');
    for (const [label, amount] of [
      ['Attached (testnet)', total],
      ['Mint fee', prepared.price],
      ['Execution + storage', total - prepared.price],
    ]) {
      const value = node('dd');
      value.append(node('span', tonNumber(amount)), ' ', node('span', 'TON'));
      breakdown.append(node('dt', label), value);
    }
    note.replaceChildren(breakdown);
  }

  review.addEventListener('click', async () => {
    if (review.disabled || local.state !== 'PENDING' || record.mint.submitted || !expired(record.mint)) return;
    if (!walletKey()) return walletButton.click();
    const previous = record.mint;
    const payer = walletKey(), epoch = draftEpoch;
    const current = () => draft.open && epoch === draftEpoch && walletKey() === payer && record.mint === previous;
    const reviewed = quote;
    quote = undefined;
    working = true;
    controls();
    note.textContent = 'Checking the drawing, name and mint price on testnet…';
    try {
      await validateMintVma(bytes, mintBudget);
      // prepareMint rejects both pending and confirmed claims, unlike confirmedMint.
      const prepared = await reader.prepareMint(bytes, record.handle);
      if (!current()) return;
      if (!reviewed || reviewed.price !== prepared.price || reviewed.message.amount !== prepared.message.amount) {
        quote = prepared;
        showQuote(prepared);
        return;
      }
      const attempt = newAttempt(prepared, payer);
      await saving;
      if (!current()) return;
      if (!await reserveRetry(record.id, previous, attempt)) {
        note.textContent = 'This mint changed. Reload before trying again.';
        return;
      }
      if (!current()) return;
      void requestMint(prepared.message, attempt);
    } catch (error) {
      if (current()) {
        note.textContent = error.message;
        void local.check();
      }
    } finally {
      working = false;
      controls();
    }
  });

  form.addEventListener('submit', async event => {
    event.preventDefault();
    if (continueButton.disabled || continueButton.type !== 'submit' || !wallet || !reader) return;
    const handle = input.value, payer = walletKey(), epoch = accountEpoch;
    const sameAccount = () => accountEpoch === epoch;
    if (!quote) {
      const reviewEpoch = draftEpoch;
      const sameDraft = () => sameAccount() && draftEpoch === reviewEpoch;
      working = true;
      controls();
      note.textContent = 'Checking the drawing, name and mint price on testnet…';
      try {
        try { await validateMintVma(bytes, mintBudget); }
        catch { throw new Error('This drawing exceeds the current testnet mint limits or is not canonical.'); }
        const prepared = await reader.prepareMint(bytes, handle);
        if (!sameDraft() || !draft.open) return;
        quote = prepared;
        showQuote(prepared);
      } catch (error) {
        if (sameDraft()) note.textContent = error.message;
      } finally {
        working = false;
        if (sameDraft() && draft.open) controls();
        else sync();
      }
      return;
    }
    await requestMint(quote.message, newAttempt(quote, payer));
  });

  function newAttempt(prepared, payer) {
    return { collection: collectionKey(), attempt: crypto.randomUUID(), state: 'APPROVING',
      payer, validUntil: walletExpiry(), price: prepared.price, amount: prepared.message.amount };
  }

  async function requestMint(message, attempt) {
    const bill = quote;
    quote = undefined;
    let requested = false, sent = false;
    const epoch = accountEpoch;
    // Keep TON Connect inside the active dialog while the wallet handles the request.
    shelveDraft();
    deliveryNote = 'Sending request to your wallet…';
    local.setState('APPROVING', attempt);
    const current = () => record.mint?.attempt === attempt.attempt;
    const stalled = setTimeout(() => {
      if (!current() || sent || local.state !== 'APPROVING') return;
      deliveryNote = 'Still sending. Check your connection and keep your wallet open.';
      showDraftReadiness();
    }, 15_000);
    const timeout = setTimeout(() => {
      if (!current()) return;
      local.setState('PENDING');
    }, attempt.validUntil * 1000 - Date.now());
    try {
      const response = wallet.send(message, attempt.payer, {
        validUntil: attempt.validUntil,
        onRequestSent: () => {
          sent = true;
          clearTimeout(stalled);
          if (!current() || local.state !== 'APPROVING') return;
          deliveryNote = 'Request sent. Check your connected wallet for approval.';
          showDraftReadiness();
        },
      });
      requested = true;
      await response;
      if (!current()) return;
      local.setState('MINTING', { ...attempt, submitted: true });
    } catch (error) {
      if (!current()) return;
      // A missing callback alone cannot prove that the bridge failed to deliver.
      if (!requested || error?.name === 'UserRejectsError' || (!sent && preflightErrors.has(error?.name))) {
        local.setState('DRAFT');
        if (draft.open && bill && epoch === accountEpoch && error?.name === 'UserRejectsError') {
          quote = bill;
          showQuote(bill);
          controls();
        } else if (draft.open && error?.name !== 'UserRejectsError') {
          note.textContent = 'Could not reach your wallet. Check the connection and try again.';
        }
      } else {
        local.setState('PENDING');
      }
    } finally {
      clearTimeout(stalled);
      clearTimeout(timeout);
    }
  }
  async function preparePreview() {
    try {
      const dimensions = await renderDraftPreview(svg, bytes);
      picture.append(drawingSizeLabel(dimensions));
      previewReady = true;
      picture.setAttribute('aria-disabled', 'false');
      if (fresh) persist();
    } catch {
      previewFailed = true;
    }
    sync();
  }
  return { show: showDraft, sync, enqueue, confirmed(item) {
    if (!draft.open) return;
    closeDraft();
    if (owns(item) || finding) openDetail(item);
    else mine.focus();
  } };
}

// A stored draft is a My card, not a received handoff that opens an editor.
const restored = loadDrafts().then(async records => {
  // Prefer a saved claim over an older duplicate with the same drawing bytes.
  records.sort((a, b) => Number(!!b.mint) - Number(!!a.mint));
  for (const record of records) await addDraft(record);
}, () => { /* Storage can be disabled; fresh handoffs still work in memory. */ }).finally(() => {
  draftsLoading = false;
  update();
});
void receiveDrawing(canvasSite, ['vma']).then(async drawing => {
  await restored;
  if (drawing) addDraft({ id: crypto.randomUUID(), handle: '', bytes: new Uint8Array(drawing.data) }, true);
});
void start();
