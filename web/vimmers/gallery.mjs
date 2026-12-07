import { compileVmsToVma, renderVmaPreview, renderDraftPreview } from '../vimmer-preview-core.mjs';
import { bindPointerFocus } from '../pointer-focus.mjs';
import { canvasSite, receiveDrawing, sendDrawing } from '../drawing-handoff.mjs';
import { loadMockMints, saveMockMint } from './mock-mints.mjs';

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

function sizeLabel({ width, height }) {
  const columns = Math.ceil(width), rows = Math.ceil(height);
  const label = node('small', `${columns} × ${rows}`, 'drawing-size');
  label.setAttribute('role', 'note');
  label.setAttribute('aria-label', `Drawing size: ${columns} by ${rows} Vimmer cells`);
  return label;
}

function preview(item, showSize = false) {
  const stage = node('div', '', 'vimmers-stage');
  const picture = drawingSvg(`Preview of ${item.handle}`);
  const fallback = node('span', 'Rendering…');
  stage.append(picture, fallback);
  (async () => {
    try {
      const dimensions = await renderVmaPreview(picture, await previewBytes(item));
      fallback.remove();
      if (showSize) stage.append(sizeLabel(dimensions));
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
back.addEventListener('click', () => detail.close());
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

bindPointerFocus(ui.drawings, 'li[aria-haspopup="dialog"]');

function card(item) {
  const li = node('li');
  li.tabIndex = 0;
  li.setAttribute('aria-label', item.handle);
  li.setAttribute('aria-haspopup', 'dialog');
  const info = node('div', '', 'vimmers-info');
  info.append(node('h3', item.handle));
  if (item.mockMint) info.append(node('span', 'Mock minted', 'label'));
  li.append(preview(item), info);
  li.addEventListener('click', () => {
    if (detail.open) return;
    li.focus({ preventScroll: true }); // Native dialog restores this card on close.
    detailItem = item;
    document.getElementById('draw-note').textContent = '';
    updateOffer();
    selectAction(draw);
    document.getElementById('detail-name').textContent = item.handle;
    detailPicture.replaceChildren(preview(item, true));
    detail.showModal();
    detail.focus({ preventScroll: true });
  });
  cards.push({ element: li, item });
  ui.drawings.append(li);
}

function update() {
  all.setAttribute('aria-pressed', String(!onlyMine));
  mine.setAttribute('aria-pressed', String(onlyMine));
  mine.disabled = mode === 'live' && !reader;
  const walletKey = account?.key;
  let visible = 0, mockCount = 0;
  for (const { element, item } of cards) {
    element.hidden = onlyMine && !item.mockMint && (!reader || !walletKey || item.ownerKey !== walletKey);
    if (item.mockMint) mockCount++;
    else if (!element.hidden) visible++;
  }
  if (!reader) {
    if (mode !== 'live') status.textContent = onlyMine
      ? mockCount ? 'Mock mints saved on this device.' : 'Studio samples aren’t owned by wallets.'
      : '';
    return;
  }
  ui.more.hidden = done || (onlyMine && !walletKey);
  ui.more.disabled = busy;
  ui.more.textContent = busy ? 'Scanning…' : scanError ? 'Retry page' : 'Scan next page ↓';
  ui.refresh.disabled = busy;
  const count = `${visible} ${visible === 1 ? 'drawing' : 'drawings'}`;
  const skipped = pending ? ` ${pending} pending ${pending === 1 ? 'claim' : 'claims'} skipped.` : '';
  if (onlyMine && !walletKey) status.textContent = mockCount
    ? 'Mock mints saved on this device. Connect to see your wallet’s drawings.' : 'Connect to see yours.';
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
  const mint = form.querySelector('button[type=submit]');
  const back = document.getElementById('draft-back');
  const bytes = new Uint8Array(drawing.data);
  draft.showModal();
  try {
    const svg = drawingSvg('Preview of drawing draft');
    const dimensions = await renderDraftPreview(svg, bytes);
    if (!draft.open) return;
    picture.replaceChildren(svg, sizeLabel(dimensions));
    picture.hidden = form.hidden = false;
    if (document.activeElement === back) input.focus();
  } catch {
    note.textContent = 'Could not open this drawing draft.';
    return;
  }

  let footerFocus = input;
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
  bindPointerFocus(draft, 'button, #draft-name-input');
  input.addEventListener('blur', finishName);
  input.addEventListener('click', () => { if (input.readOnly) editName(); });
  draft.addEventListener('click', event => {
    const button = event.target.closest('button');
    if (button && !button.disabled) button.focus();
    else if (!form.hidden && !input.disabled && picture.contains(event.target)) {
      finishName();
      input.focus();
    }
  });
  form.addEventListener('focusin', ({ target }) => { footerFocus = target; });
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
        if (!event.repeat) finishName();
      }
      return;
    }
    if (event.key === 'Enter' && event.repeat) event.preventDefault();
    if (form.hidden) return;
    if (!input.disabled && (event.key === 'i' || (active === input && event.key === 'Enter'))) {
      event.preventDefault();
      if (!event.repeat) editName(event.key === 'i');
      return;
    }
    if (!['h', 'j', 'k', 'l'].includes(event.key)) return;
    event.preventDefault();
    if (event.repeat) return;
    const actions = [input, mint].filter(control => !control.disabled);
    if (active === back) {
      if (event.key === 'j') (actions.includes(footerFocus) ? footerFocus : actions[0])?.focus();
      return;
    }
    const index = actions.indexOf(active);
    if (index < 0) return;
    if (event.key === 'k') back.focus();
    else if (event.key === 'h') actions[index - 1]?.focus();
    else if (event.key === 'l') actions[index + 1]?.focus();
  });

  input.addEventListener('input', () => { mint.disabled = !input.value.trim(); });
  form.addEventListener('submit', async event => {
    event.preventDefault();
    const handle = input.value.trim();
    if (mint.disabled || !handle) return;
    const record = { handle, bytes };
    mint.disabled = input.disabled = true;
    try {
      await mockMintsLoaded;
      await saveMockMint(record);
      card({ ...record, mockMint: true });
      update();
      draft.close();
    } catch {
      note.textContent = 'Could not save this mock mint on this device. Try again.';
      mint.disabled = input.disabled = false;
    }
  });
}

void openDraft();
void start();
