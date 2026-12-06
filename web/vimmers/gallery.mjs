import { createVmsPreview, createVmaPreview, mintedScript, validateDraftVma } from '../vimmer-preview-core.mjs';

const ui = Object.fromEntries(['mobile-address', 'desktop-address', 'wallet-button', 'wallet-note', 'all-items', 'my-items',
  'shelf-tools', 'contract', 'refresh', 'shelf-status', 'drawings', 'more'].map(id => [id, document.getElementById(id)]));
const walletButton = ui['wallet-button'];
const walletNote = ui['wallet-note'];
const all = ui['all-items'];
const mine = ui['my-items'];
const status = ui['shelf-status'];
const { mode, tonModule: moduleUrl } = document.body.dataset;
const mock = mode === 'mock';
const cards = [];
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

function preview(item, width, options) {
  const stage = node('div', '', 'vimmers-stage');
  const canvas = node('canvas');
  canvas.width = width;
  canvas.height = width * 9 / 16;
  canvas.setAttribute('role', 'img');
  canvas.setAttribute('aria-label', `Preview of ${item.handle}`);
  const fallback = node('span', 'Rendering…');
  stage.append(canvas, fallback);
  (async () => {
    try {
      let picture;
      if (item.bytes) {
        picture = await createVmaPreview(canvas, item.bytes, options);
      } else {
        picture = await createVmsPreview(canvas, await scriptFor(item));
      }
      picture.render();
      fallback.remove();
    } catch {
      canvas.hidden = true;
      fallback.textContent = 'Preview unavailable';
    }
  })();
  return stage;
}

const detail = document.getElementById('drawing-detail');
const detailPicture = document.getElementById('detail-picture');
const actions = [...detail.querySelectorAll('.detail-actions button')];
const [draw, offer, back] = actions;
let selectedAction, detailItem, launchToken;

function selectAction(button) {
  selectedAction = button;
  for (const action of actions) action.classList.toggle('is-selected', action === button);
}
function updateOffer() {
  offer.disabled = !(detailItem?.id && account?.key && detailItem.ownerKey && detailItem.ownerKey !== account.key);
  if (offer.disabled && selectedAction === offer) selectAction(draw);
}
for (const button of actions) {
  button.addEventListener('focus', () => selectAction(button));
  button.addEventListener('pointermove', event => {
    if (event.pointerType === 'mouse' && !button.disabled) button.focus({ preventScroll: true });
  });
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
back.addEventListener('click', () => detail.close());
detail.addEventListener('close', () => {
  launchToken = detailItem = null;
  detailPicture.replaceChildren();
});

// Keep large redraws below HTTP request-target limits; fragments aren't sent to the server.
// Keep only navigation state on the gallery history entry, never wallet data.
draw.addEventListener('click', async () => {
  if (!detailItem || launchToken) return;
  const item = detailItem, token = launchToken = {};
  const local = ['localhost', '127.0.0.1'].includes(location.hostname);
  const url = new URL('/canvas?from=vimmers', local ? location.origin : 'https://vimmer.dev');
  try {
    const vms = item.sourceUrl ? '@vimmy' : item.bytes ? await mintedScript(item.bytes) : item.source;
    url.searchParams.set('vms', vms);
    if (url.search.length > 6000) {
      url.searchParams.set('vms', '@fragment');
      url.hash = new URLSearchParams({ vms }).toString();
    }
    if (launchToken !== token || !detail.open) return;
    history.replaceState({ galleryReturn: { key: item.id ?? item.handle, onlyMine, connected: !!account?.key,
      pageStart: cards.find(card => card.item === item).pageStart } }, '');
    detail.close();
    location.assign(url.href);
  } catch {
    if (launchToken === token) document.getElementById('draw-note').textContent = 'Could not open this drawing. Try again.';
  } finally {
    if (launchToken === token) launchToken = null;
  }
});

function restoreSelection(saved) {
  if (!saved) return;
  const card = cards.find(({ item }) => (item.id ?? item.handle) === saved.key);
  if (!card) return;
  onlyMine = saved.onlyMine && !!account?.key;
  update();
  if (card.element.hidden) { onlyMine = false; update(); }
  card.element.focus();
  history.replaceState(null, '');
}
window.addEventListener('pageshow', event => { if (event.persisted) restoreSelection(history.state?.galleryReturn); });

function card(item) {
  const li = node('li');
  li.tabIndex = 0;
  li.setAttribute('aria-label', item.handle);
  li.setAttribute('aria-haspopup', 'dialog');
  const info = node('div', '', 'vimmers-info');
  info.append(node('h3', item.handle));
  li.append(preview(item, 480), info);
  li.addEventListener('pointermove', event => {
    if (event.pointerType === 'mouse' && !event.buttons && document.activeElement !== li) {
      li.focus({ preventScroll: true });
    }
  });
  li.addEventListener('click', () => {
    if (detail.open) return;
    li.focus({ preventScroll: true }); // Native dialog restores this card on close.
    detailItem = item;
    document.getElementById('draw-note').textContent = '';
    updateOffer();
    selectAction(draw);
    document.getElementById('detail-name').textContent = item.handle;
    detailPicture.replaceChildren(preview(item, 1600));
    detail.showModal();
    detail.focus({ preventScroll: true });
  });
  cards.push({ element: li, item, ownerKey: item.ownerKey, pageStart: cursor.toString() });
  ui.drawings.append(li);
}

function update() {
  all.setAttribute('aria-pressed', String(!onlyMine));
  mine.setAttribute('aria-pressed', String(onlyMine));
  mine.disabled = mode === 'live' && !reader;
  const walletKey = account?.key;
  let visible = 0;
  for (const { element, ownerKey } of cards) {
    element.hidden = onlyMine && (!reader || !walletKey || ownerKey !== walletKey);
    if (!element.hidden) visible++;
  }
  if (!reader) {
    if (mode !== 'live') status.textContent = onlyMine ? 'Studio samples aren’t owned by wallets.' : '';
    return;
  }
  ui.more.hidden = done || (onlyMine && !walletKey);
  ui.more.disabled = busy;
  ui.more.textContent = busy ? 'Scanning…' : scanError ? 'Retry page' : 'Scan next page ↓';
  ui.refresh.disabled = busy;
  const count = `${visible} ${visible === 1 ? 'drawing' : 'drawings'}`;
  const skipped = pending ? ` ${pending} pending ${pending === 1 ? 'claim' : 'claims'} skipped.` : '';
  if (onlyMine && !walletKey) status.textContent = 'Connect to see yours.';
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
    cards.length = 0;
    ui.drawings.replaceChildren();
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

all.addEventListener('click', () => { onlyMine = false; update(); });
mine.addEventListener('click', () => { onlyMine = true; update(); });
ui.more.addEventListener('click', () => { void scan(); });
ui.refresh.addEventListener('click', () => { void scan(true); });

function navigateDrawings(key, active) {
  const visible = [...ui.drawings.children].filter(card => !card.hidden);
  const index = visible.indexOf(active);
  const filter = onlyMine ? mine : all;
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
    case 'k': next = visible[index - columns]; break;
  }
  next?.focus();
  return true;
}

const modalOpen = () => [...document.querySelectorAll('dialog[open], [aria-modal="true"]')]
  .some(dialog => dialog.getClientRects().length > 0);

// Check before the wallet's Escape handler can dismiss its modal.
window.addEventListener('keydown', event => {
  if (event.key !== 'Escape' || event.defaultPrevented || event.repeat || event.isComposing ||
      event.altKey || event.ctrlKey || event.metaKey || event.shiftKey || modalOpen()) return;
  const active = document.activeElement;
  if (active?.isContentEditable || active?.closest('input, textarea, select')) return;
  event.preventDefault();
  location.assign(document.querySelector('#vimmers-name a').href);
}, { capture: true });

document.addEventListener('keydown', event => {
  if (event.defaultPrevented || event.repeat || event.isComposing ||
      event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;

  const active = document.activeElement;
  if (active?.isContentEditable || active?.closest('input, textarea, select')) return;

  if (!['h', 'j', 'k', 'l', 'Enter', 'Backspace', 'Delete'].includes(event.key)) return;
  if (modalOpen()) return;

  if ('hjkl'.includes(event.key) && navigateDrawings(event.key, active)) {
    event.preventDefault();
    return;
  }

  let button;
  switch (event.key) {
    case 'j': button = all; break;
    case 'k': button = mine; break;
    case 'Enter':
      if (active?.parentElement === ui.drawings) {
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
      if (account && !ui.drawings.contains(active)) button = walletButton;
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

function enableWallet(backend, network) {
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
  walletButton.disabled = false;
  walletButton.addEventListener('click', async () => {
    walletButton.disabled = true;
    openingWallet = !account;
    if (openingWallet) walletNote.textContent = '';
    updateWalletButton(network);
    try {
      // Browsing should not contact wallet registries or try to restore a session.
      if (!wallet) {
        wallet = await backend.createWallet(next => setAccount(next, network), failed);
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

async function resumeWallet(backend, network, saved) {
  enableWallet(backend, network);
  if (saved?.connected) {
    try { wallet = await backend.createWallet(next => setAccount(next, network), () => {}); }
    catch { /* Still return to the drawing under All when restoration fails. */ }
  }
}

async function start() {
  // Only restore an incoming trip. Draw may start an outgoing one while the wallet module loads.
  const saved = history.state?.galleryReturn;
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
        await resumeWallet(development, development.network, saved);
      } catch {
        walletNote.textContent = 'Could not load wallet connection. Reload to try again.';
      }
    }
    restoreSelection(saved);
    return;
  }
  status.textContent = 'Opening the archive…';
  try {
    const live = await import(moduleUrl);
    reader = live.reader;
    ui.contract.href = explorer(reader.address);
    ui['shelf-tools'].hidden = false;
    await resumeWallet(live, reader.network, saved);
    const returnPage = BigInt(saved?.pageStart ?? -1);
    do {
      const pageStart = cursor;
      await scan();
      if (pageStart >= returnPage || cursor <= pageStart) break;
    } while (!done && !scanError);
    restoreSelection(saved);
  } catch {
    status.textContent = 'Vimmers could not load. Reload to try again.';
  }
}

async function openDraftFromFragment() {
  const fragment = new URLSearchParams(location.hash.slice(1));
  if (!fragment.has('draft')) return;
  const encoded = fragment.get('draft');
  // Consume the handoff so copying the gallery URL doesn't share a private draft.
  history.replaceState(history.state, '', location.pathname + location.search);
  const draft = document.getElementById('drawing-draft');
  draft.showModal();
  try {
    if (!encoded || encoded.length > 10924 || !/^[A-Za-z0-9+/]+={0,2}$/.test(encoded)) {
      throw new Error('Invalid draft');
    }
    const bytes = Uint8Array.from(atob(encoded), c => c.charCodeAt(0));
    await validateDraftVma(bytes);
    if (!draft.open) return;
    document.getElementById('draft-picture').append(
      preview({ handle: 'drawing draft', bytes }, 960, { exactInk: true, ink: '#303532' }));
    document.getElementById('draft-name').hidden = false;
  } catch {
    document.getElementById('draft-note').textContent = 'Could not open this drawing draft.';
  }
}

void openDraftFromFragment();
void start();
