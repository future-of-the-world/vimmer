import {
  renderVmaPreview,
  renderDraftPreview,
  drawingIdentity,
  validateMintVma,
  validatorPlan,
} from '../vimmer-preview-renderer.mjs';
import { bindPointerFocus } from '../pointer-focus.mjs';
import { bindBackdropDismiss, drawingSizeLabel } from '../drawing-dialog.mjs';
import { receiveDrawing, sendDrawing } from '../drawing-handoff.mjs';
import {
  deleteDraft,
  drawingCache,
  loadDrafts,
  renameDraft,
  reserveRetry,
  saveDraft,
  saveMint,
} from './draft-store.mjs';

// Old mock links carried an optional build marker. Leave other gallery URLs alone.
const galleryUrl = new URL(location.href);
if (galleryUrl.searchParams.has('offers', 'demo')) {
  galleryUrl.searchParams.delete('offers', 'demo');
  galleryUrl.searchParams.delete('v');
  history.replaceState(history.state, '', galleryUrl);
}

const ui = Object.fromEntries(
  ['mobile-address', 'desktop-address', 'wallet-button', 'wallet-note', 'my-items', 'shelf-status', 'drawings'].map(
    id => [id, document.getElementById(id)],
  ),
);
const walletButton = ui['wallet-button'];
const walletNote = ui['wallet-note'];
let draftWalletNote = '';
const walletWidget = document.getElementById('tc-widget-root');
const mine = ui['my-items'];
const find = document.getElementById('find-items');
const prompt = document.getElementById('find-prompt');
const query = document.getElementById('find-name');
let finding = false,
  returnFocus;
const status = ui['shelf-status'];
function showLoadError() {
  status.replaceChildren(node('span', 'Could not load drawings — reload page', 'load-error'));
}
const { mode, tonModule: moduleUrl } = document.body.dataset;
const hoverFocus = matchMedia('(any-hover: hover) and (any-pointer: fine)');
const canHoverFocus = () => hoverFocus.matches && !document.documentElement.hasAttribute('data-phone');
const cards = [];
const draftCards = new Set();
let draftsLoading = true;
let reader,
  mintBudget,
  wallet,
  account,
  walletReady = false,
  openingWallet = false,
  archiveFailed = false;
let accountEpoch = 0,
  syncDraft = () => {};
const localDrawings = new Map();
let collection;
const collectionKey = () => collection && collection.network + ':' + collection.address;
let archive;
const indexes = new Map();
const networkName = network => (network === 'testnet' ? 'Testnet' : 'Mainnet');
const explorer = address =>
  `https://${collection.network === 'testnet' ? 'testnet.' : ''}tonviewer.com/${encodeURIComponent(address)}`;
const shortWallet = address => `${address.slice(0, 4)}...${address.slice(-4)}`;
const walletKey = () => account?.key;
const tonNumber = nano => {
  const fraction = (nano % 1_000_000_000n).toString().padStart(9, '0').replace(/0+$/, '');
  return `${nano / 1_000_000_000n}${fraction ? `.${fraction}` : ''}`;
};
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

function preview(item, stageClass = 'gallery-stage', ready = () => {}) {
  const stage = node('div', '', stageClass);
  const picture = drawingSvg(`Preview of ${item.handle}`);
  stage.append(picture);
  (async () => {
    try {
      const dimensions = await renderVmaPreview(picture, item.bytes);
      stage.append(drawingSizeLabel(dimensions));
      ready(dimensions);
    } catch {
      picture.setAttribute('hidden', '');
      stage.append(node('span', 'Preview unavailable', 'preview-message'));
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
const title = document.getElementById('detail-name');
const reveal = document.getElementById('reveal-name');
function fitName() {
  if (!detail.open || !detailItem || !title.isConnected) return;
  const full = detailItem.handle;
  // Names contain only ASCII characters in the same monospace face.
  const width = title.getBoundingClientRect().width;
  reveal.style.whiteSpace = 'nowrap';
  reveal.textContent = full;
  const natural = reveal.getBoundingClientRect().width;
  reveal.disabled = natural <= width;
  if (reveal.disabled) {
    reveal.removeAttribute('aria-expanded');
    return;
  }
  if (reveal.getAttribute('aria-expanded') === 'true') {
    reveal.style.whiteSpace = 'normal';
    return;
  }
  reveal.setAttribute('aria-expanded', 'false');
  const count = Math.max(2, Math.floor(((width - 1) * full.length) / natural) - 1);
  reveal.textContent = full.slice(0, Math.ceil(count / 2)) + '…' + full.slice(-Math.floor(count / 2));
}
reveal.addEventListener('click', () => {
  reveal.setAttribute('aria-expanded', String(reveal.getAttribute('aria-expanded') !== 'true'));
  fitName();
});
new ResizeObserver(fitName).observe(title);
document.fonts.addEventListener('loadingdone', fitName);

function bindPreview(picture, warning, launch) {
  const dialog = picture.closest('dialog');
  const clearWarning = () => {
    warning.textContent = '';
  };
  dialog.addEventListener('focusin', clearWarning);
  dialog.addEventListener('close', clearWarning);
  picture.addEventListener('keydown', event => {
    if (
      !['Enter', ' '].includes(event.key) ||
      event.isComposing ||
      event.ctrlKey ||
      event.altKey ||
      event.shiftKey ||
      event.metaKey
    )
      return;
    event.preventDefault();
    if (!event.repeat) picture.click();
  });
  picture.addEventListener('click', () => {
    if (picture.getAttribute('aria-disabled') !== 'true') launch();
  });
}

bindPointerFocus(detail, '.canvas-preview, #detail-ton', canHoverFocus);
detail.addEventListener('keydown', event => {
  if (
    event.defaultPrevented ||
    event.isComposing ||
    event.ctrlKey ||
    event.altKey ||
    event.shiftKey ||
    event.metaKey ||
    !['KeyJ', 'KeyK'].includes(event.code)
  )
    return;
  const actions = reveal.disabled ? [detailPicture, detailTon] : [detailPicture, reveal, detailTon];
  const index = actions.indexOf(event.target);
  if (index < 0 && event.target !== detail) return;
  event.preventDefault();
  actions[index + (event.code === 'KeyJ' ? 1 : -1)]?.focus();
});
bindBackdropDismiss(detail, () => detail.close());
detail.addEventListener('close', () => {
  launchToken = detailItem = null;
  detailPicture.replaceChildren();
});

bindPreview(detailPicture, drawNote, async () => {
  if (!detailItem || launchToken) return;
  const item = detailItem,
    token = (launchToken = {});
  try {
    await sendDrawing(new URL('/canvas?from=gallery', location.origin), async () => ({
      kind: 'vma',
      data: item.bytes.slice().buffer,
    }));
    if (launchToken === token && detail.open) detail.close();
  } catch {
    if (launchToken === token) drawNote.textContent = 'Allow pop-ups to open Canvas';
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
  const info = node('div', '', 'gallery-info');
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

function openDetail(item, transition) {
  detailItem = item;
  drawNote.textContent = '';
  detailTon.href = explorer(item.address);
  detailPicture.setAttribute('aria-disabled', 'true');
  reveal.setAttribute('aria-label', item.handle);
  if (transition?.picture) {
    // Keep the draft's SVG and full name in place through confirmation.
    reveal.setAttribute('aria-expanded', 'true');
    const stage = node('div', '', 'drawing-dialog-preview');
    stage.append(...transition.picture.childNodes);
    detailPicture.replaceChildren(stage);
    detailPicture.setAttribute('aria-disabled', 'false');
  } else {
    reveal.removeAttribute('aria-expanded');
    const stage = preview(item, 'drawing-dialog-preview', dimensions => {
      if (detailPicture.firstChild !== stage) return;
      detailPicture.setAttribute('aria-disabled', String(!dimensions));
    });
    detailPicture.replaceChildren(stage);
  }
  detail.style.bottom = '';
  detail.showModal();
  fitName();
  if (transition) {
    // Center in the space above the removed status row, keeping the top edge fixed.
    const removed = transition.height - detail.getBoundingClientRect().height;
    if (removed > 0) detail.style.bottom = removed + 'px';
  }
  if (!transition || transition.focusPicture) detailPicture.focus({ preventScroll: true });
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
    markCard(entry, '');
    if (!element.hidden) first ??= element;
    if (name === prefix) exact ??= element;
  }
  if (exact && ui.drawings.firstElementChild !== exact) ui.drawings.prepend(exact);
  if (archive?.error) showLoadError();
  else status.textContent = archive?.complete && prefix && !first ? `No names start with ${nameQuery}` : '';
}

function renderShelf() {
  const walletKey = account?.key;
  let hasOwnedDrawing = false;
  for (const entry of cards) {
    entry.element.hidden = !owns(entry.item);
    markCard(entry, '');
    if (!entry.element.hidden) hasOwnedDrawing = true;
  }
  if (!walletKey) status.textContent = '';
  else if (archive?.error) showLoadError();
  else if (archive?.complete && !hasOwnedDrawing && !draftsLoading && !draftCards.size) {
    status.textContent = 'No drawings found for this wallet';
  } else status.textContent = '';
}

// Only a complete prefix covers more specific queries. The matching cards
// already contain verified drawings; never treat a partial page as complete.
const searched = new Map();
function findByName(prefix) {
  const controller = new AbortController();
  const view = (archive = { controller });
  const { signal } = controller;
  const now = Date.now();
  for (const [name, until] of searched) if (now >= until) searched.delete(name);
  view.complete = !/^[a-z0-9_]{1,64}$/.test(prefix) || [...searched.keys()].some(name => prefix.startsWith(name));
  update();
  if (view.complete) return;

  let after;
  const observer = new IntersectionObserver(
    entries => {
      if (signal.aborted || !entries.some(entry => entry.isIntersecting)) return;
      observer.disconnect();
      void load();
    },
    { rootMargin: '400px' },
  );
  async function load() {
    try {
      await restored;
      if (signal.aborted) return;
      const page = await reader.search(prefix, after, drawingCache, signal);
      if (signal.aborted) return;
      for (const item of page.items) {
        const local = localDrawings.get(item.id);
        if (local) await local.match(item);
        else card(item);
        if (signal.aborted) return;
      }
      after = page.after;
      if (!after) {
        view.complete = true;
        searched.set(prefix, now + (page.items.length ? 60000 : 15000));
      }
      update();
      if (!after) return;
      const last = ui.drawings.querySelectorAll('li:not([hidden])');
      if (!last.length) return load();
      observer.observe(last[last.length - 1]);
    } catch (error) {
      if (signal.aborted) return;
      console.warn('[gallery] search', error);
      view.error = true;
      update();
    }
  }
  const timer = setTimeout(load, 300);
  signal.addEventListener(
    'abort',
    () => {
      clearTimeout(timer);
      observer.disconnect();
    },
    { once: true },
  );
}

function scan() {
  archive?.controller?.abort();
  if (finding && reader?.search) return findByName(query.value.trim().toLowerCase());
  const owner = finding ? undefined : walletKey();
  if (!reader || (!finding && !owner)) {
    archive = undefined;
    update();
    return;
  }
  let view = indexes.get(owner);
  if (!view) {
    view = { offset: 0, rows: new Map() };
    indexes.set(owner, view);
  }
  archive = view;
  view.error = undefined;
  view.complete = false;
  update();
  if (!view.loading) void loadMatches(view, owner);
}

async function loadMatches(view, owner) {
  view.loading = true;
  try {
    await restored;
    while (archive === view) {
      const prefix = finding ? query.value.trim().toLowerCase() : '';
      const matches =
        !finding || prefix ? [...view.rows.values()].filter(item => item.handle.toLowerCase().startsWith(prefix)) : [];
      if (matches.length) {
        const remote = [];
        for (const row of matches) {
          // Local attempts are confirmed by the contract, never by a delayed index.
          const local = localDrawings.get(row.id);
          if (!local) remote.push(row);
          else {
            await local.match(row);
            if (archive !== view) return;
            view.rows.delete(row.id);
          }
        }
        // Publish each batch before loading the next drawing batch.
        const batchSize = 50;
        for (let i = 0; i < remote.length; i += batchSize) {
          if (i && finding && query.value.trim().toLowerCase() !== prefix) break;
          const items = await reader.drawings(remote.slice(i, i + batchSize), drawingCache);
          if (archive !== view) return;
          for (const item of items) {
            if (!localDrawings.has(item.id)) card(item);
            view.rows.delete(item.id);
          }
          update();
        }
        if (!remote.length) update();
      } else if (!view.done) {
        const page = await reader.page(view.offset, owner);
        for (const item of page.items) view.rows.set(item.id, item);
        view.offset = page.offset;
        view.done = page.done;
      } else {
        // A saved drawing absent from My may have changed hands since the last visit.
        if (owner) {
          for (const local of localDrawings.values()) {
            if (local.stale(owner)) void local.check();
          }
        }
        view.complete = true;
        break;
      }
    }
  } catch (error) {
    console.warn('[gallery] load drawings', error);
    view.error = true;
  } finally {
    view.loading = false;
    if (archive === view) update();
  }
}

mine.addEventListener('click', showMine);
mine.addEventListener('focus', showMine);
function enterFind(from, edit) {
  if (!finding) {
    returnFocus = from === find || from === document.body ? mine : from;
    finding = true;
    scan();
  }
  if (edit) query.focus();
}
find.addEventListener('focus', event => enterFind(event.relatedTarget ?? find, false));
find.addEventListener('click', () => enterFind(find, true));
query.addEventListener('input', scan);
query.addEventListener('keydown', event => {
  if (
    event.isComposing ||
    event.altKey ||
    event.ctrlKey ||
    event.metaKey ||
    event.shiftKey ||
    !['Enter', 'ArrowDown'].includes(event.key)
  )
    return;
  event.preventDefault();
  if (!event.repeat) ui.drawings.querySelector('li:not([hidden])')?.focus();
});

const activeFilter = () => (finding ? find : mine);
function navigateDrawings(key, active) {
  const visible = [...ui.drawings.children].filter(card => !card.hidden);
  const index = visible.indexOf(active);
  const filter = activeFilter();
  if (index < 0) {
    if (key !== 'KeyL' || (active !== document.body && active !== mine)) return false;
    (visible[0] ?? filter).focus();
    return true;
  }

  // Follow the rendered grid, including after a resize or an ownership filter.
  const nextRow = visible.findIndex(card => card.offsetTop !== visible[0].offsetTop);
  const columns = nextRow < 0 ? visible.length : nextRow;
  const column = index % columns;
  let next;
  switch (key) {
    case 'KeyH':
      next = column ? visible[index - 1] : filter;
      break;
    case 'KeyL':
      if (column + 1 < columns) next = visible[index + 1];
      break;
    case 'KeyJ':
      next = visible[index + columns];
      break;
    case 'KeyK':
      next = finding && index < columns ? query : visible[index - columns];
      break;
  }
  next?.focus();
  return true;
}

const modalOpen = () =>
  [...document.querySelectorAll('dialog[open], [aria-modal="true"]')].some(
    dialog => dialog.getClientRects().length > 0,
  );

function showMine() {
  if (!finding) return;
  finding = false;
  // Restore shelf order after promoting an exact name in the results.
  for (const { element } of cards) ui.drawings.append(element);
  scan();
}

// Check before the wallet's Escape handler can dismiss its modal.
window.addEventListener(
  'keydown',
  event => {
    if (
      event.key !== 'Escape' ||
      event.defaultPrevented ||
      event.repeat ||
      event.isComposing ||
      event.altKey ||
      event.ctrlKey ||
      event.metaKey ||
      event.shiftKey ||
      modalOpen()
    )
      return;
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
    location.assign(document.querySelector('#gallery-name a').href);
  },
  { capture: true },
);

document.addEventListener('keydown', event => {
  if (
    event.defaultPrevented ||
    event.repeat ||
    event.isComposing ||
    event.altKey ||
    event.ctrlKey ||
    event.metaKey ||
    event.shiftKey
  )
    return;

  const active = document.activeElement;
  if (active?.isContentEditable || active?.closest('input, textarea, select')) return;

  if (modalOpen()) return;
  if (event.code === 'Slash' || (active === find && (event.code === 'KeyL' || event.key === 'Enter'))) {
    event.preventDefault();
    enterFind(active, true);
    return;
  }
  if (
    (event.code === 'KeyJ' && (active === mine || active === document.body)) ||
    (event.code === 'KeyK' && active === find)
  ) {
    event.preventDefault();
    (event.code === 'KeyJ' ? find : mine).focus();
    return;
  }
  if (active === find) return;

  if (['KeyH', 'KeyJ', 'KeyK', 'KeyL'].includes(event.code) && navigateDrawings(event.code, active)) {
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

const wrongNetwork = network => `Switch to a ${network} wallet`;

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
  draftWalletNote = account?.wrongNetwork
    ? wrongNetwork(network)
    : account?.invalid
      ? 'Wallet details unavailable'
      : '';
  walletNote.textContent = account?.wrongNetwork
    ? wrongNetwork(network)
    : account?.invalid
      ? 'Wallet address or network unavailable'
      : '';
  syncDraft();
  if (changed) {
    indexes.clear();
    searched.clear();
    for (let i = cards.length - 1; i >= 0; i--) {
      if (localDrawings.has(cards[i].item.id)) continue;
      cards[i].element.remove();
      cards.splice(i, 1);
    }
    scan();
    if (walletKey() && reader?.discoverMints) void recoverWallet(walletKey(), accountEpoch);
  } else update();
}

// A discarded or edited refund must not be re-imported at every reconnect.
// This local acknowledgement is never used as evidence of payment.
function handled(token, write = false) {
  try {
    const key = 'vimmers:handled:' + collectionKey();
    const seen = JSON.parse(localStorage.getItem(key) || '[]');
    if (seen.includes(token)) return true;
    if (write) localStorage.setItem(key, JSON.stringify([token, ...seen.slice(0, 63)]));
  } catch {
    /* Local storage is optional. */
  }
  return false;
}

async function recoverWallet(payer, epoch) {
  try {
    await restored;
    const attempts = await reader.discoverMints(payer);
    for (const { id, bytes, handle, outcome, ...attempt } of attempts) {
      if (epoch !== accountEpoch) return;
      if (handled(attempt.token)) continue;
      const mint = {
        ...attempt,
        collection: collectionKey(),
        attempt: attempt.token,
        state: 'MINTING',
        submitted: true,
      };
      const known = localDrawings.get(id);
      if (known) {
        known.recover(mint);
        continue;
      }
      const record = { id: crypto.randomUUID(), bytes: new Uint8Array(bytes), handle, mint };
      await addDraft(record, false, true);
    }
  } catch (error) {
    console.warn('[mint] wallet history', error);
  }
}

async function enableWallet(backend, network) {
  setAccount(null, network);
  const failed = error => {
    draftWalletNote =
      error?.name === 'WalletWrongNetworkError'
        ? wrongNetwork(network)
        : error?.name === 'UserRejectsError'
          ? 'Connection canceled'
          : 'Could not connect wallet';
    switch (error?.name) {
      case 'WalletWrongNetworkError':
        walletNote.textContent = wrongNetwork(network);
        break;
      case 'UserRejectsError':
        walletNote.textContent = 'Connection canceled in the wallet';
        break;
      case 'WalletTransportError':
        walletNote.textContent = 'Wallet unreachable — check your connection';
        break;
      case 'ManifestNotFoundError':
      case 'ManifestContentErrorError':
        walletNote.textContent = 'Wallet setup failed — reload page';
        break;
      default:
        walletNote.textContent = 'Wallet connection failed — try again';
    }
    syncDraft();
  };
  const initialize = async () => {
    wallet = await backend.createWallet(next => setAccount(next, network), failed);
  };
  // Only start TON Connect on entry when it has a saved connection to restore.
  if (backend.hasWalletSession()) {
    try {
      await initialize();
    } catch (error) {
      failed(error);
    }
  }
  walletButton.addEventListener('click', async () => {
    if (walletButton.disabled) return;
    walletButton.disabled = true;
    openingWallet = !account;
    if (openingWallet) {
      walletNote.textContent = draftWalletNote = '';
      syncDraft();
    }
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
      if (openingWallet) {
        openingWallet = false;
        syncDraft();
      }
      updateWalletButton(network);
      walletButton.disabled = false;
    }
  });
  walletReady = true;
  walletButton.disabled = false;
  syncDraft();
}

async function start() {
  if (mode !== 'live') {
    walletButton.hidden = true;
    status.textContent = 'TON is not configured in this build';
    return;
  }
  try {
    const live = await import(moduleUrl);
    collection = live.reader(await drawingIdentity(), await validatorPlan());
    for (const local of localDrawings.values()) local.restore();
    reader = collection;
    mintBudget = live.mintBudget;
    for (const local of localDrawings.values()) local.resume();
    syncDraft();
    scan();
    await enableWallet(live, reader.network);
  } catch (error) {
    archiveFailed = true;
    console.warn('[gallery] startup', error);
    showLoadError();
    syncDraft();
  }
}

document.addEventListener('visibilitychange', () => {
  if (!document.hidden) for (const local of localDrawings.values()) local.resume();
});

function mintNotice(message, id, editor) {
  const target = editor?.activeNote() ?? (detail.open && detailItem?.id === id ? drawNote : walletNote);
  const text = node('span', message, 'mint-notice');
  target.replaceChildren(text);
  setTimeout(() => text.remove(), 5500);
}

function mintFeedback(error) {
  switch (error?.mintCode) {
    case 'INVALID_NAME':
      return node('span', 'Letters, numbers and underscores only', 'long-hint');
    case 'NAME_CLAIMED':
      return 'Name already taken';
    case 'DRAWING_CLAIMED':
      return 'Drawing already claimed';
    case 'VALIDATOR_CAPACITY':
    case 'MESSAGE_TOO_LARGE':
      return 'Drawing too complex';
    case 'MINT_PAUSED':
      return node('span', 'Minting paused — try again later', 'long-hint');
    default:
      return 'Mint unavailable — try again';
  }
}

function drawingTooComplex(error) {
  // The Wasm validator throws Rust error strings.
  switch (error?.message ?? error) {
    case 'mint VMA too large':
    case 'too many strokes':
    case 'mint VMA dot work exceeds limit':
      return true;
    default:
      return false;
  }
}

const walletExpiry = () => Math.floor(Date.now() / 1000) + 300;
const expired = mint => Date.now() >= mint.validUntil * 1000;
const preflightErrors = new Set([
  'WalletNotConnectedError',
  'WalletNotInjectedError',
  'WalletWrongNetworkError',
  'WalletNotSupportFeatureError',
]);

async function drawingId(bytes) {
  const digest = (await drawingIdentity())(bytes);
  return Array.from(digest, byte => byte.toString(16).padStart(2, '0')).join('');
}

// The storage key belongs to a local edit. The geometry ID identifies the
// drawing across handoffs, the public archive and individual claim reads.
async function addDraft(record, fresh = false, recovered = false) {
  // A damaged or unsupported local draft stays editable/discardable but
  // must never be restored as an NFT or queried under a made-up ID.
  let id;
  try {
    id = await drawingId(record.bytes);
  } catch {
    id = 'draft:' + record.id;
  }
  const known = localDrawings.get(id);
  if (known) {
    if (fresh) known.open();
    return;
  }
  let editor, entry, item, reading, polling;
  const local = {
    open,
    confirm,
    check,
    restore,
    resume,
    state: 'DRAFT',
    setState,
    stale: owner => item?.cached && item.ownerKey === owner,
    recover(mint) {
      if (!item && local.state === 'DRAFT' && !record.mint) setState('MINTING', mint);
    },
    match(row) {
      // Restored geometry was verified above. Refresh only ownership for a known mint.
      if (!item || item.address !== row.address) return check();
      if (item.cached) confirm({ ...item, owner: row.owner, ownerKey: row.ownerKey });
    },
  };
  localDrawings.set(id, local);
  if (recovered) {
    try {
      await saveDraft(record);
    } catch (error) {
      console.warn('[mint] recovered draft', error);
    }
  }

  function open() {
    if (item) return openDetail(item);
    (editor ??= createDraftEditor(record, fresh, shelve, unshelve, local, id)).show();
  }
  function markDraft() {
    markCard(entry, local.state === 'MINTING' ? 'MINTING' : 'DRAFT');
  }
  function shelve(focus = false) {
    if (item) return;
    const handle = record.handle.trim() || 'Untitled draft';
    if (!entry) {
      entry = drawingCard({ handle, bytes: record.bytes }, open);
      draftCards.add(entry);
      ui.drawings.prepend(entry.element);
    }
    markDraft();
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
    const previous = record.mint;
    record.mint = mint;
    const write = () => saveMint(record.id, mint, previous);
    if (editor) editor.enqueue(write);
    else
      void write().catch(() => {
        /* Keep the in-memory state when storage is disabled. */
      });
  }
  function setState(state, attempt = record.mint) {
    if (item || localDrawings.get(id) !== local) return;
    clearTimeout(polling);
    polling = undefined;
    local.state = state;
    remember(state === 'DRAFT' ? null : { ...attempt, collection: collectionKey(), state });
    if (entry) markDraft();
    editor?.sync();
    resume();
  }
  function confirm(next, competing = false) {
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
    }
    const { handle, ownerKey, address } = item;
    if (
      record.mint?.ownerKey !== ownerKey ||
      record.mint?.address !== address ||
      record.mint?.collection !== collectionKey()
    ) {
      remember({ collection: collectionKey(), handle, ownerKey, address });
    }
    clearTimeout(polling);
    polling = undefined;
    editor?.confirmed(item, competing);
  }
  async function readClaim() {
    const attempt = record.mint;
    const key = BigInt('0x' + id);
    try {
      if (attempt?.token && reader.mintOutcome) {
        const result = await reader.mintOutcome(key, attempt);
        if (!result || item || record.mint !== attempt || localDrawings.get(id) !== local) return;
        if (result.state === 'submitted') {
          if (!attempt.submitted) setState('MINTING', { ...attempt, submitted: true });
          return;
        }
        const notice = {
          drawing: 'Drawing already minted — mint price refunded',
          name: 'Name already taken — mint price refunded',
          refunded: 'Mint failed — mint price refunded',
          declined: 'Mint failed — funds returned',
        }[result.state];
        if (!notice && !result.item) return;
        handled(attempt.token, true);
        if (result.item) confirm(result.item, !!notice);
        else setState('DRAFT');
        update();
        if (notice) mintNotice(notice, id, editor);
        return;
      }
      const result = await reader.confirmedMint(key);
      if (result && !record.mint?.token && localDrawings.get(id) === local) {
        confirm(result);
        update();
      }
    } catch (error) {
      // Neither missing history nor an RPC outage proves a refund.
      console.warn('[mint] confirmation', error);
    } finally {
      reading = null;
    }
  }
  function check() {
    if (reader) return (reading ??= readClaim());
  }
  async function resume() {
    if (!reader || item || local.state === 'DRAFT' || local.state === 'APPROVING' || document.hidden) return;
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
    if (!collection || item || id.startsWith('draft:')) return;
    const existing = cards.find(card => card.item.id === id);
    if (existing) {
      cards.splice(cards.indexOf(existing), 1);
      entry = existing;
      if (!record.mint?.token) {
        confirm(existing.item);
        update();
        return;
      }
      draftCards.add(entry);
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
    if (!item && entry) markDraft();
    editor?.sync();
    update();
    if (reader) resume();
  }

  restore();
  if (fresh) open();
  else if (!item) shelve();
}

function createDraftEditor(record, fresh, shelveDraft, removeDraftCard, local, id) {
  const draft = document.getElementById('draft-editor').content.firstElementChild.cloneNode(true);
  const picture = draft.querySelector('#draft-picture');
  const note = draft.querySelector('#draft-note');
  const storageNote = draft.querySelector('#draft-storage-note');
  const form = draft.querySelector('#draft-mint');
  const input = form.elements.namedItem('drawing-name');
  const continueButton = draft.querySelector('#draft-action');
  const discardButton = draft.querySelector('#discard-draft');
  const info = draft.querySelector('#mint-info');
  let expiryTimer;
  const canvasNote = draft.querySelector('#canvas-note');
  const { bytes } = record;
  let launching = false;
  picture.setAttribute('aria-disabled', 'true');
  bindPreview(picture, canvasNote, async () => {
    if (launching) return;
    launching = true;
    try {
      await sendDrawing(new URL('/canvas?from=gallery', location.origin), async () => ({
        kind: 'vma',
        data: bytes.slice().buffer,
      }));
      if (draft.open) dismissDraft();
    } catch (error) {
      console.warn('[mint] open Canvas', error);
      canvasNote.textContent = 'Allow pop-ups to open Canvas';
    } finally {
      launching = false;
    }
  });
  const svg = drawingSvg('Preview of drawing draft');
  // The preview engine loads asynchronously; keep the empty canvas from reading as a blank drawing.
  const loading = node('span', 'Loading…', 'preview-loading');
  picture.replaceChildren(loading, svg);
  input.value = record.handle;

  let saved = !fresh,
    saving = Promise.resolve(),
    discarding = false;
  function enqueue(write) {
    saving = saving.then(write).catch(error => {
      console.warn('[mint] save draft', error);
      storageNote.textContent = 'Could not save draft';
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
    walletObserver.observe(walletWidget, {
      childList: true,
      subtree: true,
      attributes: true,
      attributeFilter: ['inert'],
    });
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
  bindBackdropDismiss(draft, () => {
    if (!walletPicker()) dismissDraft();
  });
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
    if (
      active !== document.body &&
      active !== draft &&
      draft.contains(active) &&
      !active.hidden &&
      !active.disabled &&
      !walletWidget.contains(active)
    )
      return;
    const action = continueButton.disabled ? null : continueButton;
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
  input.addEventListener('click', () => {
    if (input.readOnly) editName();
  });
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
    if (event.defaultPrevented || event.isComposing || event.shiftKey || event.metaKey || event.ctrlKey || event.altKey)
      return;
    const active = document.activeElement;
    if (event.key === 'Escape' && active === input) {
      event.preventDefault();
      finishNameAndFocus(discardButton.disabled ? draft : discardButton);
      return;
    }
    if (active === input && !input.readOnly) {
      if (event.code === 'KeyI') {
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
    if (!input.disabled && (event.code === 'KeyI' || (active === input && event.key === 'Enter'))) {
      event.preventDefault();
      if (!event.repeat) editName(event.code === 'KeyI');
      return;
    }
    const previous = event.code === 'KeyK' || event.code === 'KeyH';
    const next = event.code === 'KeyJ' || event.code === 'KeyL';
    if (!previous && !next) return;
    event.preventDefault();
    if (event.repeat) return;
    const actions = [picture, input, continueButton, discardButton].filter(
      control => !control.disabled && !control.hidden,
    );
    const index = actions.indexOf(active);
    if (index >= 0) actions[index + (previous ? -1 : 1)]?.focus();
    else if (active === draft) actions[0]?.focus();
  });

  let previewStarted = false,
    previewReady = false,
    previewFailed = false;
  let working = false;
  let quote,
    draftEpoch = 0;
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
    const locked = local.state !== 'DRAFT';
    const mint = record.mint;
    const retry = local.state === 'PENDING' && !mint.submitted && expired(mint);
    input.hidden = discardButton.hidden = locked;
    continueButton.hidden = locked && !retry;
    scheduleExpiry();
    info.hidden = !locked;
    info.querySelector('strong').textContent = record.handle;
    continueButton.disabled =
      continueButton.hidden ||
      discarding ||
      !walletReady ||
      openingWallet ||
      working ||
      previewFailed ||
      (connected &&
        (!previewReady ||
          archiveFailed ||
          !reader ||
          !input.value.trim() ||
          (retry && !!mint.payer && mint.payer !== walletKey())));
    discardButton.disabled = input.disabled = discarding || locked;
    restoreActionFocus();
  };
  const showDraftReadiness = () => {
    if (local.state === 'MINTING' || (local.state === 'PENDING' && !expired(record.mint))) {
      note.textContent = 'Waiting for confirmation';
      return;
    }
    if (working) return;
    const mint = record.mint;
    note.textContent = previewFailed
      ? ''
      : !walletKey()
        ? draftWalletNote
        : local.state === 'PENDING' && expired(mint) && mint.payer && mint.payer !== walletKey()
          ? 'Reconnect the original wallet'
          : '';
  };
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
    } catch (error) {
      console.warn('[mint] discard draft', error);
      storageNote.textContent = 'Could not discard draft';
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
      [`Attached (${reader.network})`, total],
      ['Mint fee', prepared.price],
      ['Execution + storage', total - prepared.price],
    ]) {
      const value = node('dd');
      value.append(node('span', tonNumber(amount)), ' ', node('span', 'TON'));
      breakdown.append(node('dt', label), value);
    }
    note.replaceChildren(breakdown);
  }

  form.addEventListener('submit', async event => {
    event.preventDefault();
    if (continueButton.disabled || continueButton.type !== 'submit' || !wallet || !reader) return;
    const previous = record.mint;
    const payer = walletKey(),
      epoch = draftEpoch,
      handle = input.value;
    const current = () => draft.open && epoch === draftEpoch && walletKey() === payer && record.mint === previous;
    const reviewed = quote?.expiresAt <= Date.now() ? undefined : quote;
    if (reviewed && local.state === 'DRAFT') {
      working = true;
      // Do not leave a previous bill looking actionable while the
      // cross-tab reservation is still being committed.
      note.replaceChildren();
      controls();
      const attempt = newAttempt(reviewed, payer);
      try {
        await saving;
        if (!current() || quote !== reviewed) return;
        if (!(await reserveRetry(record.id, null, attempt))) {
          note.textContent = 'Mint changed — reload to sync';
          return;
        }
        if (!current() || quote !== reviewed) {
          await saveMint(record.id, null, attempt);
          return;
        }
      } catch (error) {
        console.warn('[mint] save draft', error);
        storageNote.textContent = 'Could not save draft';
        return;
      } finally {
        working = false;
        controls();
      }
      await requestMint(reviewed.message, attempt);
      return;
    }
    let retry;
    quote = undefined;
    working = true;
    controls();
    note.textContent = 'Checking…';
    try {
      let work;
      try {
        work = await validateMintVma(bytes, mintBudget);
      } catch (error) {
        if (current()) {
          console.warn('[mint] validation', error, { bytes: bytes.length, limits: mintBudget });
          if (drawingTooComplex(error)) note.textContent = 'Drawing too complex';
          else {
            showInvalidDrawing();
            note.textContent = '';
          }
          if (previous) void local.check();
        }
        return;
      }
      // A late wallet response may have reached the chain while this tab
      // was offline. Don't offer another payment when the first is visible.
      if (previous?.token && reader.mintOutcome) {
        const outcome = await reader.mintOutcome(BigInt('0x' + (await drawingId(bytes))), previous);
        if (!current()) return;
        if (outcome) {
          await local.check();
          return;
        }
      }
      // prepareMint rejects both pending and confirmed claims, unlike confirmedMint.
      const attemptId = reviewed?.attemptId ?? crypto.randomUUID();
      const prepared = { ...(await reader.prepareMint(bytes, handle, work, attemptId)), attemptId };
      if (!current()) return;
      // Rotation can change the recipient or policy revision without changing the price.
      if (
        !reviewed ||
        reviewed.price !== prepared.price ||
        reviewed.message.amount !== prepared.message.amount ||
        reviewed.message.address !== prepared.message.address ||
        reviewed.message.payload !== prepared.message.payload
      ) {
        quote = prepared;
        showQuote(prepared);
        return;
      }
      const attempt = newAttempt(prepared, payer);
      await saving;
      if (!current()) return;
      if (!(await reserveRetry(record.id, previous, attempt))) {
        if (current()) {
          console.warn('[mint] RETRY_CONFLICT');
          note.textContent = 'Mint changed — reload to sync';
        }
        return;
      }
      if (!current()) {
        await saveMint(record.id, previous, attempt);
        return;
      }
      retry = attempt;
      quote = prepared;
    } catch (error) {
      if (current()) {
        console.warn('[mint]', error?.mintCode ?? 'PREFLIGHT_FAILED', error);
        note.replaceChildren(mintFeedback(error));
        if (previous || error?.mintCode === 'DRAWING_CLAIMED') void local.check();
      }
    } finally {
      working = false;
      if (!retry) {
        controls();
        if (!current()) showDraftReadiness();
      }
    }
    if (retry) await requestMint(quote.message, retry);
  });

  function newAttempt(prepared, payer) {
    return {
      collection: collectionKey(),
      attempt: prepared.attemptId,
      ...prepared.tracking,
      state: 'APPROVING',
      payer,
      validUntil: walletExpiry(),
      price: prepared.price,
      amount: prepared.message.amount,
    };
  }

  async function requestMint(message, attempt) {
    const bill = quote;
    quote = undefined;
    let requested = false,
      sent = false;
    const epoch = accountEpoch;
    // Keep TON Connect inside the active dialog while the wallet handles the request.
    shelveDraft();
    local.setState('APPROVING', attempt);
    const current = () => record.mint?.attempt === attempt.attempt && !record.mint.submitted;
    const timeout = setTimeout(
      () => {
        if (!current()) return;
        local.setState('PENDING');
      },
      attempt.validUntil * 1000 - Date.now(),
    );
    try {
      const response = wallet.send(message, attempt.payer, {
        validUntil: attempt.validUntil,
        onRequestSent: () => {
          sent = true;
        },
      });
      requested = true;
      await response;
      if (!current()) return;
      local.setState('MINTING', { ...attempt, submitted: true });
      // A failed scheduling hint cannot undo wallet submission.
      void Promise.resolve()
        .then(() => reader.notifyMint?.(id))
        .catch(() => {});
    } catch (error) {
      if (!current()) return;
      if (error?.name !== 'UserRejectsError') {
        console.warn('[mint] wallet', error?.code, error?.name, error?.message);
      }
      // A missing callback alone cannot prove that the bridge failed to deliver.
      if (!requested || error?.name === 'UserRejectsError' || (!sent && preflightErrors.has(error?.name))) {
        local.setState('DRAFT');
        if (draft.open && bill && epoch === accountEpoch && error?.name === 'UserRejectsError') {
          quote = bill;
          showQuote(bill);
          controls();
          continueButton.focus({ preventScroll: true });
        } else if (draft.open && error?.name !== 'UserRejectsError') {
          note.textContent = 'Reconnect your wallet';
        }
      } else {
        local.setState('PENDING');
      }
    } finally {
      clearTimeout(timeout);
    }
  }
  function showInvalidDrawing() {
    previewFailed = true;
    picture.setAttribute('aria-disabled', 'true');
    picture.setAttribute('aria-label', 'Invalid drawing');
    picture.replaceChildren(node('span', 'Invalid drawing', 'preview-message'));
  }
  async function preparePreview() {
    try {
      const dimensions = await renderDraftPreview(svg, bytes);
      loading.remove();
      picture.append(drawingSizeLabel(dimensions));
      previewReady = true;
      picture.setAttribute('aria-disabled', 'false');
      if (fresh) persist();
    } catch (error) {
      console.warn('[mint] preview', error);
      showInvalidDrawing();
    }
    sync();
  }
  return {
    show: showDraft,
    sync,
    enqueue,
    activeNote: () => (draft.open ? note : null),
    confirmed(item, competing) {
      if (!draft.open) return;
      const transition = {
        picture: previewReady ? picture : null,
        focusPicture: document.activeElement === picture,
        height: draft.getBoundingClientRect().height,
      };
      closeDraft();
      if (competing || owns(item) || finding) openDetail(item, transition);
      else mine.focus();
    },
  };
}

// A stored draft is a My card, not a received handoff that opens an editor.
const restored = loadDrafts()
  .then(
    async records => {
      // Prefer a saved claim over an older duplicate with the same geometry.
      records.sort((a, b) => Number(!!b.mint) - Number(!!a.mint));
      for (const record of records) await addDraft(record);
    },
    () => {
      /* Storage can be disabled; fresh handoffs still work in memory. */
    },
  )
  .finally(() => {
    draftsLoading = false;
    update();
  });
void receiveDrawing(location.origin, ['vma']).then(async drawing => {
  await restored;
  if (drawing) addDraft({ id: crypto.randomUUID(), handle: '', bytes: new Uint8Array(drawing.data) }, true);
});
void start();
