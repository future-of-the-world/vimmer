import { compileVmsToVma, renderVmaPreview, renderDraftPreview } from '../vimmer-preview-core.mjs';
import { bindPointerFocus } from '../pointer-focus.mjs';
import { bindBackdropDismiss, drawingSizeLabel } from '../drawing-dialog.mjs';
import { canvasSite, receiveDrawing, sendDrawing } from '../drawing-handoff.mjs';
import { loadMockMints, saveMockMint } from './mock-mints.mjs';

const ui = Object.fromEntries(['mobile-address', 'desktop-address', 'wallet-button', 'wallet-note', 'all-items', 'my-items',
  'shelf-tools', 'contract', 'refresh', 'shelf-status', 'drawings', 'more'].map(id => [id, document.getElementById(id)]));
const walletButton = ui['wallet-button'];
const walletNote = ui['wallet-note'];
const all = ui['all-items'];
const mine = ui['my-items'];
const find = document.getElementById('find-items');
const prompt = document.getElementById('find-prompt');
const query = document.getElementById('find-name');
const wide = matchMedia('(min-width: 48rem)');
let finding = false, returnFocus, pager, phoneMine;
const status = ui['shelf-status'];
const { mode, tonModule: moduleUrl } = document.body.dataset;
const mock = mode === 'mock';
const cards = [];
const samplePreviews = new WeakMap();
let reader, wallet, account, onlyMine = true, openingWallet = false;
let cursor = -1n, pending = 0, done = false, busy = false, scanError;
const networkName = network => network === 'testnet' ? 'Testnet' : 'Mainnet';
const explorer = address => `https://${reader.network === 'testnet' ? 'testnet.' : ''}tonviewer.com/${encodeURIComponent(address)}`;
const shortWallet = address => `${address.slice(0, 4)}...${address.slice(-4)}`;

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
const actionRow = detail.querySelector('.detail-actions');
const actions = [...actionRow.querySelectorAll('button')];
const [draw, offer] = actions;
let selectedAction, detailItem, launchToken;

function selectAction(button) {
  selectedAction = button;
  for (const action of actions) action.classList.toggle('is-selected', action === button);
}
function updateOffer() {
  const ownItem = !!(detailItem?.mockMint || (account?.key && detailItem?.ownerKey === account.key));
  offer.hidden = ownItem;
  offer.disabled = !(detailItem?.id && account?.key && detailItem.ownerKey) || ownItem;
  if (offer.disabled && selectedAction === offer) selectAction(draw);
}
bindPointerFocus(actionRow, 'button');
for (const button of actions) {
  button.addEventListener('focus', () => selectAction(button));
}
detail.addEventListener('keydown', event => {
  if (event.metaKey || event.altKey || event.ctrlKey || event.shiftKey || event.isComposing) return;
  if (!['h', 'l', 'Enter'].includes(event.key)) return;
  event.preventDefault();
  if (event.repeat) return;
  const available = actions.filter(action => !action.disabled);
  if (event.key === 'Enter') selectedAction.click();
  else available[available.indexOf(selectedAction) + (event.key === 'h' ? -1 : 1)]?.focus();
});
bindBackdropDismiss(detail, () => detail.close());
detail.addEventListener('close', () => {
  launchToken = detailItem = null;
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
    if (launchToken === token) document.getElementById('draw-note').textContent =
      'Could not open this drawing. Allow pop-ups and try again.';
  } finally {
    if (launchToken === token) launchToken = null;
  }
});

function bindCards(drawings) {
  // A deliberate mouse move onto a result hands off focus even while Find is editing.
  bindPointerFocus(drawings, 'li[aria-haspopup="dialog"]', () => !modalOpen(), query);
}
bindCards(ui.drawings);

function drawingCard(item) {
  const li = node('li');
  li.tabIndex = 0;
  li.setAttribute('aria-label', item.handle);
  li.setAttribute('aria-haspopup', 'dialog');
  const info = node('div', '', 'vimmers-info');
  info.append(node('h3', item.handle));
  li.append(preview(item), info);
  li.addEventListener('click', () => {
    if (detail.open) return;
    li.focus({ preventScroll: true }); // Native dialog restores this card on close.
    detailItem = item;
    document.getElementById('draw-note').textContent = '';
    updateOffer();
    selectAction(draw);
    document.getElementById('detail-name').textContent = item.handle;
    detailPicture.replaceChildren(preview(item));
    detail.showModal();
    detail.focus({ preventScroll: true });
  });
  return li;
}

function card(item) {
  const element = drawingCard(item);
  cards.push({ element, item });
  ui.drawings.append(element);
}

function syncFilters() {
  all.setAttribute('aria-pressed', String(!finding && !onlyMine));
  mine.setAttribute('aria-pressed', String(!finding && onlyMine));
  find.setAttribute('aria-pressed', String(finding));
  prompt.hidden = !finding;
  mine.disabled = mode === 'live' && !reader;
}

function update() {
  syncFilters();
  if (pager) {
    pager.allowSlidePrev = pager.params.allowSlidePrev = !mine.disabled;
    renderShelf(false, ui);
    phoneMine['shelf-tools'].hidden = ui['shelf-tools'].hidden;
    phoneMine.contract.href = ui.contract.href;
    renderShelf(true, phoneMine);
    return;
  }
  if (!finding) return renderShelf(onlyMine, ui);

  const prefix = query.value.toLowerCase();
  let first, exact;
  for (const { element, item } of cards) {
    const name = item.handle.toLowerCase();
    element.hidden = !prefix || !name.startsWith(prefix);
    if (!element.hidden) first ??= element;
    if (name === prefix) exact ??= element;
  }
  if (exact && ui.drawings.firstElementChild !== exact) ui.drawings.prepend(exact);
  status.textContent = prefix && !first ? `No names start with ${query.value}${reader && !done ? ' on pages scanned' : ''}` : '';
  if (reader) {
    ui.more.hidden = done;
    ui.more.disabled = ui.refresh.disabled = busy;
    ui.more.textContent = busy ? 'Scanning…' : scanError ? 'Retry page' : 'Scan next page ↓';
    if (scanError) status.textContent = `Could not read Vimmers. ${scanError}`;
  }
}

function renderShelf(onlyMine, panel) {
  const { drawings, 'shelf-status': status, more, refresh } = panel;
  const walletKey = account?.key;
  let visible = 0, hasLocalDrawings = false;
  let next = drawings.firstElementChild;
  for (const entry of cards) {
    const { item } = entry;
    const hidden = onlyMine && !item.mockMint && (!reader || !walletKey || item.ownerKey !== walletKey);
    if (panel !== phoneMine) entry.element.hidden = hidden;
    else if (hidden) {
      if (entry.ownedElement && entry.ownedElement === next) next = next.nextElementSibling;
      entry.ownedElement?.remove();
    } else {
      // Keep owned cards mounted in archive order across tab switches.
      entry.ownedElement ??= drawingCard(item);
      if (entry.ownedElement === next) next = next.nextElementSibling;
      else drawings.insertBefore(entry.ownedElement, next);
    }
    if (item.mockMint) hasLocalDrawings = true;
    else if (!hidden) visible++;
  }
  if (!reader) {
    if (mode !== 'live') status.textContent = onlyMine && !hasLocalDrawings
      ? 'Studio samples aren’t owned by wallets.' : '';
    else if (panel === phoneMine) status.textContent = ui['shelf-status'].textContent;
    return;
  }
  more.hidden = done || (onlyMine && !walletKey);
  more.disabled = busy;
  more.textContent = busy ? 'Scanning…' : scanError ? 'Retry page' : 'Scan next page ↓';
  refresh.disabled = busy;
  const count = `${visible} ${visible === 1 ? 'drawing' : 'drawings'}`;
  const skipped = pending ? ` ${pending} pending ${pending === 1 ? 'claim' : 'claims'} skipped.` : '';
  if (onlyMine && !walletKey) status.textContent = 'Connect to see your wallet’s drawings.';
  else if (busy) status.textContent = 'Reading TON… Each page can take a few seconds.';
  else if (scanError) status.textContent = `Could not read Vimmers. ${scanError} Retry this page or refresh.`;
  else if (!done) status.textContent = `${count} ${onlyMine ? 'owned on pages scanned' : 'loaded'}. Scan the next page to continue.${skipped}`;
  else if (!visible) status.textContent = `${onlyMine ? 'No drawings found for this wallet.' : 'No minted drawings yet.'}${skipped}`;
  else status.textContent = `${count} ${onlyMine ? 'owned by this wallet' : 'in the archive'}.${skipped}`;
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
      cards[i].ownedElement?.remove();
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

all.addEventListener('click', () => selectFilter(false));
mine.addEventListener('click', () => selectFilter(true));
function enterFind(from, edit) {
  if (!finding) {
    returnFocus = from === find || from === document.body ? (onlyMine ? mine : all) : from;
    finding = true;
    update();
  }
  if (edit) query.focus();
}
function syncFindWidth() {
  find.hidden = !wide.matches || document.documentElement.hasAttribute('data-phone');
  if (find.hidden && finding) selectFilter(onlyMine);
}
syncFindWidth();
wide.addEventListener('change', syncFindWidth);
find.addEventListener('focus', event => enterFind(event.relatedTarget ?? find, false));
find.addEventListener('click', () => enterFind(find, true));
for (const button of [mine, all]) button.addEventListener('focus', () => {
  if (!find.hidden) selectFilter(button === mine);
});
query.addEventListener('input', update);
query.addEventListener('keydown', event => {
  if (event.isComposing || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey ||
      !['Enter', 'ArrowDown'].includes(event.key)) return;
  event.preventDefault();
  if (!event.repeat) ui.drawings.querySelector('li:not([hidden])')?.focus();
});
function bindShelfActions(panel) {
  panel.more.addEventListener('click', () => { void scan(); });
  panel.refresh.addEventListener('click', () => { void scan(true); });
}
bindShelfActions(ui);

const activeDrawings = () => pager && onlyMine ? phoneMine.drawings : ui.drawings;
const activeFilter = () => finding ? find : onlyMine ? mine : all;
function navigateDrawings(key, active) {
  const visible = [...activeDrawings().children].filter(card => !card.hidden);
  const index = visible.indexOf(active);
  const filter = activeFilter();
  if (index < 0) {
    if (key !== 'l' || (active !== document.body && active !== mine && active !== all)) return false;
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

function selectFilter(next) {
  if (pager) {
    if (onlyMine !== next) pager.slideTo(next ? 0 : 1);
    return;
  }
  if (finding) {
    finding = false;
    query.value = '';
    // Restore shelf order after promoting an exact name in the results.
    for (const { element } of cards) ui.drawings.append(element);
  }
  onlyMine = next;
  update();
}

async function enablePhonePager() {
  if (!document.documentElement.hasAttribute('data-phone')) return;
  const content = ui.drawings.closest('.shelf-content');
  const viewport = content.parentElement;
  // Copy only the empty shelf controls, before the first cards are loaded.
  const owned = content.cloneNode(true);
  owned.querySelector('#find-prompt').remove();
  const panel = Object.fromEntries([...owned.querySelectorAll('[id]')].map(element => {
    const id = element.id;
    element.removeAttribute('id');
    return [id, element];
  }));
  let Swiper;
  try {
    ({ S: Swiper } = await import('./vendor/swiper/swiper-core.min.mjs'));
  } catch {
    // The filter buttons still work if the optional pager can't load.
    return;
  }

  phoneMine = panel;
  bindCards(panel.drawings);
  bindShelfActions(panel);
  const wrapper = node('div', '', 'swiper-wrapper');
  for (const slide of [owned, content]) slide.classList.add('swiper-slide');
  wrapper.append(owned, content);
  viewport.append(wrapper);
  viewport.classList.add('has-pager');

  const reducedMotion = matchMedia('(prefers-reduced-motion: reduce)');
  const speed = () => reducedMotion.matches ? 0 : 200;
  let clipTimer;
  const restoreClip = () => viewport.classList.remove('is-swiping');
  function showSelected(swiper) {
    onlyMine = swiper.activeIndex === 0;
    for (const [slide, inactive] of [[owned, !onlyMine], [content, onlyMine]]) {
      slide.inert = inactive;
    }
    syncFilters();
  }
  const swipe = new Swiper(viewport, {
    init: false,
    initialSlide: onlyMine ? 0 : 1,
    allowSlidePrev: !mine.disabled,
    speed: speed(),
    threshold: 8,
    longSwipesRatio: .25,
    simulateTouch: false,
    touchStartPreventDefault: false,
    on: {
      init: showSelected,
      slideChange: showSelected,
      sliderFirstMove() {
        clearTimeout(clipTimer);
        viewport.classList.add('is-swiping');
      },
      transitionEnd(swiper) {
        if (!swiper.touchEventsData.isTouched) restoreClip();
      },
      touchEnd(swiper, event) {
        // A release at the edge might not start a transition at all.
        if (viewport.classList.contains('is-swiping')) {
          clearTimeout(clipTimer);
          clipTimer = setTimeout(restoreClip, swiper.params.speed + 50);
        }
        if (event.type !== 'touchcancel' && event.type !== 'pointercancel') return;
        // Swiper routes cancellation through its release handler. Snap back
        // without letting that handler interpret the cancelled drag as a flick.
        swiper.swipeDirection = undefined;
        swiper.slideTo(swiper.activeIndex);
      },
    },
  });
  swipe.init();
  document.addEventListener('pointercancel', event => {
    const data = swipe.touchEventsData;
    const { pointerId, touchId } = data;
    if (pointerId !== event.pointerId || touchId == null) return;
    requestAnimationFrame(() => {
      // Core ignores pointer cancellation while tracking a Touch. If WebKit
      // did not send the matching touchcancel, finish that same gesture here.
      if (data.pointerId === pointerId && data.touchId === touchId) {
        swipe.onTouchEnd({
          type: 'touchcancel', target: viewport, changedTouches: [{ identifier: touchId }],
        });
      }
    });
  }, { passive: true });
  pager = swipe;
  update();
  reducedMotion.addEventListener('change', () => { pager.params.speed = speed(); });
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
  if (active?.parentElement === activeDrawings()) {
    event.preventDefault();
    activeFilter().focus();
    return;
  }
  if (finding && !active?.closest('input, textarea, select')) {
    event.preventDefault();
    selectFilter(onlyMine);
    (returnFocus?.isConnected && !returnFocus.hidden && returnFocus !== find ? returnFocus : onlyMine ? mine : all).focus();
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
  if (!find.hidden) {
    if (event.key === '/' || (active === find && ['l','Enter'].includes(event.key))) {
      event.preventDefault();
      enterFind(active, true);
      return;
    }
    if ((event.key === 'j' && (active === all || (active === document.body && !onlyMine))) ||
        (event.key === 'k' && active === find)) {
      event.preventDefault();
      (event.key === 'j' ? find : all).focus();
      return;
    }
  }
  if (!['h', 'j', 'k', 'l', 'Enter', 'Backspace', 'Delete'].includes(event.key)) return;
  if (active === find) return;

  if ('hjkl'.includes(event.key) && navigateDrawings(event.key, active)) {
    event.preventDefault();
    return;
  }

  let button;
  switch (event.key) {
    case 'j': button = all; break;
    case 'k': button = mine; break;
    case 'Enter':
      if (active?.parentElement === activeDrawings()) {
        event.preventDefault();
        active.click();
        return;
      }
      if (active !== document.body && active !== mine && active !== all) return;
      // Enter here belongs to the wallet shortcut, not native filter activation.
      event.preventDefault();
      if (!account) button = walletButton;
      break;
    case 'Backspace':
    case 'Delete':
      if (account && !activeDrawings().contains(active)) button = walletButton;
      break;
  }
  if (!button || button.disabled || button.hidden) return;
  event.preventDefault();
  if ((active === mine || active === all) && (button === mine || button === all)) button.focus();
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
  updateOffer();
  const address = account?.key ? shortWallet(account.address) : '';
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
    walletButton.hidden = !mock;
    [
      { handle: 'vimmy', sourceUrl: '/assets/vimmy.vms' },
      { handle: 'a small diamond', source: 'a(kl)a(jl)a(hj)a(hk)' },
      { handle: 'two rooms', source: "galkahj'gdlgalkahjg" },
    ].forEach(card);
    update();
    if (mock) {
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
    if (phoneMine) phoneMine['shelf-status'].textContent = status.textContent;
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
  bindPointerFocus(draft, 'button, #draft-name-input');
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
    const previous = event.key === 'k' || event.key === 'h';
    const next = event.key === 'j' || event.key === 'l';
    if (!previous && !next) return;
    event.preventDefault();
    if (event.repeat) return;
    const actions = [input, continueButton].filter(control => !control.disabled);
    const index = actions.indexOf(active);
    if (index >= 0) actions[index + (previous ? -1 : 1)]?.focus();
  });

  input.addEventListener('input', () => { continueButton.disabled = !input.value.trim(); });
  form.addEventListener('submit', async event => {
    event.preventDefault();
    const handle = input.value.trim();
    if (continueButton.disabled || !handle) return;
    const record = { handle, bytes };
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
void enablePhonePager();
void start();
