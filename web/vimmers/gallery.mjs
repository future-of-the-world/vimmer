import { renderVmaPreview, renderDraftPreview, validateMintVma } from '../vimmer-preview-core.mjs';
import { bindPointerFocus } from '../pointer-focus.mjs';
import { bindBackdropDismiss, drawingSizeLabel } from '../drawing-dialog.mjs';
import { canvasSite, receiveDrawing, sendDrawing } from '../drawing-handoff.mjs';

// Old mock links carried an optional build marker. Leave other gallery URLs alone.
const galleryUrl = new URL(location.href);
if (galleryUrl.searchParams.has('offers', 'demo')) {
  galleryUrl.searchParams.delete('offers', 'demo');
  galleryUrl.searchParams.delete('v');
  history.replaceState(history.state, '', galleryUrl);
}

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
const hoverFocus = matchMedia('(any-hover: hover) and (any-pointer: fine)');
const canHoverFocus = () => hoverFocus.matches && !document.documentElement.hasAttribute('data-phone');
const cards = [];
let reader, mintBudget, wallet, account, walletReady = false, openingWallet = false;
let accountEpoch = 0, hasConnected = false, syncDraft = () => {};
const mintStatus = document.getElementById('mint-status');
function showMintStatus(message) {
  mintStatus.hidden = !message;
  mintStatus.textContent = message;
}
let cursor = -1n, pending = 0, done = false, busy = false, refreshQueued = false, scanError;
const networkName = network => network === 'testnet' ? 'Testnet' : 'Mainnet';
const explorer = address => `https://${reader.network === 'testnet' ? 'testnet.' : ''}tonviewer.com/${encodeURIComponent(address)}`;
const shortWallet = address => `${address.slice(0, 4)}...${address.slice(-4)}`;
const walletKey = () => account?.key;
const tonAmount = nano => {
  const fraction = (nano % 1_000_000_000n).toString().padStart(9, '0').replace(/0+$/, '');
  return `${nano / 1_000_000_000n}${fraction ? `.${fraction}` : ''} TON`;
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

function preview(item) {
  const stage = node('div', '', 'vimmers-stage');
  const picture = drawingSvg(`Preview of ${item.handle}`);
  const fallback = node('span', 'Rendering…');
  stage.append(picture, fallback);
  (async () => {
    try {
      const dimensions = await renderVmaPreview(picture, item.bytes);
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
const drawNote = document.getElementById('draw-note');
const draw = document.getElementById('draw');
let detailItem, launchToken;

bindPointerFocus(draw.parentElement, 'button', canHoverFocus);
detail.addEventListener('keydown', event => {
  if (event.target !== detail || event.key !== 'Enter' || event.isComposing ||
      event.ctrlKey || event.altKey || event.shiftKey || event.metaKey) return;
  event.preventDefault();
  if (!event.repeat) draw.click();
});
bindBackdropDismiss(detail, () => detail.close(), detail.querySelector('.drawing-card'));
detail.addEventListener('close', () => {
  launchToken = detailItem = null;
  detailPicture.replaceChildren();
});

draw.addEventListener('click', async () => {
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
    document.getElementById('detail-name').textContent = item.handle;
    detailPicture.replaceChildren(preview(item));
    detail.showModal();
    detail.focus({ preventScroll: true });
  });
  return { element: li, item, mark };
}

function card(item) {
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
  mine.disabled = !reader;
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
    markCard(entry, owns(item) ? 'YOURS' : '');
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
  let visible = 0;
  for (const entry of cards) {
    entry.element.hidden = !owns(entry.item);
    markCard(entry, '');
    if (!entry.element.hidden) visible++;
  }
  if (!reader) return;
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
    if (refreshQueued) {
      refreshQueued = false;
      void scan(true);
    } else update();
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
      (event.key === 'k' && active === find && !mine.disabled)) {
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
  walletButton.textContent = account ? 'Switch wallet' : opening ? 'Opening…' : 'Connect';
  if (account) walletButton.setAttribute('aria-label', 'Switch TON wallet account');
  else walletButton.removeAttribute('aria-label');
  if (opening) walletButton.setAttribute('aria-busy', 'true');
  else walletButton.removeAttribute('aria-busy');
  walletButton.title = account ? 'Disconnect and choose another account' : opening ? '' : `Connect TON ${networkName(network)} wallet`;
}

function setAccount(next, network) {
  const changed = walletKey() !== next?.key;
  if (changed) {
    accountEpoch++;
    showMintStatus('');
    if (detail.open) detail.close();
  }
  account = next;
  syncDraft();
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
  };
  const initialize = async () => {
    wallet = await backend.createWallet(next => setAccount(next, network), failed);
  };
  // Only start TON Connect on entry when it has a saved connection to restore.
  if (backend.hasWalletSession()) {
    try { await initialize(); }
    catch (error) { failed(error); }
  }
  walletReady = true;
  walletButton.disabled = false;
  syncDraft();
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
      await wallet.open();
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
    walletButton.hidden = true;
    find.disabled = true;
    status.textContent = 'TON testnet is not configured in this build.';
    return;
  }
  status.textContent = 'Opening the archive…';
  try {
    const live = await import(moduleUrl);
    ({ reader, mintBudget } = live);
    ui.contract.href = explorer(reader.address);
    ui['shelf-tools'].hidden = false;
    await Promise.all([enableWallet(live, reader.network), scan()]);
  } catch {
    status.textContent = 'Vimmers could not load. Reload to try again.';
    syncDraft();
  }
}

const incoming = receiveDrawing(canvasSite, ['vma']);
async function openDraft() {
  const drawing = await incoming;
  if (!drawing) return;
  const draft = document.getElementById('drawing-draft');
  const picture = document.getElementById('draft-picture');
  const note = document.getElementById('draft-note');
  const form = document.getElementById('draft-mint');
  const input = form.elements.namedItem('drawing-name');
  const continueButton = form.querySelector('button[type=submit]');
  const connect = document.getElementById('draft-connect');
  const resume = document.getElementById('resume-draft');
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
    const previous = event.key === 'k' || event.key === 'h';
    const next = event.key === 'j' || event.key === 'l';
    if (!previous && !next) return;
    event.preventDefault();
    if (event.repeat) return;
    const actions = [input, continueButton].filter(control => !control.disabled);
    const index = actions.indexOf(active);
    if (index >= 0) actions[index + (previous ? -1 : 1)]?.focus();
  });

  let working = false, submitted = false, quote;
  const controls = () => {
    continueButton.textContent = quote ? 'Open wallet' : 'Review mint';
    connect.hidden = !walletReady || !!walletKey() || working || submitted;
    continueButton.disabled = !walletReady || !walletKey() || !input.value.trim() || working || submitted;
    input.disabled = working || submitted;
  };
  syncDraft = () => {
    quote = undefined;
    controls();
    if (!working && !submitted) note.textContent = walletKey() ? '' : walletReady
      ? 'Connect a TON testnet wallet to mint this drawing.'
      : 'Minting requires a live testnet connection.';
  };
  connect.addEventListener('click', () => {
    // TON Connect's modal is outside this native dialog's top layer.
    draft.close();
    resume.hidden = false;
    walletButton.click();
  });
  resume.addEventListener('click', () => {
    resume.hidden = true;
    draft.showModal();
    editName();
  });
  input.addEventListener('input', syncDraft);
  form.addEventListener('submit', async event => {
    event.preventDefault();
    if (continueButton.disabled || !wallet || !reader) return;
    const handle = input.value.trim(), payer = walletKey(), epoch = accountEpoch;
    const sameAccount = () => accountEpoch === epoch;
    if (!quote) {
      working = true;
      controls();
      note.textContent = 'Checking the drawing, name and mint price on testnet…';
      try {
        try { await validateMintVma(bytes, mintBudget); }
        catch { throw new Error('This drawing exceeds the current testnet mint limits or is not canonical.'); }
        const prepared = await reader.prepareMint(bytes, handle);
        if (!sameAccount() || !draft.open) return;
        quote = prepared;
        const allowance = BigInt(prepared.message.amount) - prepared.price;
        note.textContent = `Testnet mint price: ${tonAmount(prepared.price)}. Attach ${tonAmount(allowance)} for contract execution; unused TON is returned. Your wallet shows the total.`;
      } catch (error) {
        if (sameAccount()) note.textContent = error.message;
      } finally {
        working = false;
        if (sameAccount()) {
          controls();
          if (quote && draft.open) continueButton.focus();
        } else syncDraft();
      }
      return;
    }
    const { id, message } = quote;
    quote = undefined;
    let requested = false;
    working = true;
    controls();
    try {
      // Open the SDK from this click and let its own confirmation/deep link take focus.
      draft.close();
      const response = wallet.mint(message, payer);
      requested = true;
      showMintStatus('Review the mint and amount in your wallet.');
      await response;
      submitted = true;
      if (!sameAccount()) return;
      showMintStatus('Wallet submitted the mint. Waiting for testnet confirmation…');
      const stopAt = Date.now() + 300_000;
      while (sameAccount() && Date.now() < stopAt) {
        let item;
        try { item = await reader.confirmedMint(id); }
        catch { /* An RPC outage is not proof that the mint failed. */ }
        if (!sameAccount()) return;
        if (item) {
          card(item);
          update();
          if (item.ownerKey === payer && item.handle.toLowerCase() === handle.toLowerCase()) {
            showMintStatus('Mint confirmed on TON testnet. ');
            const itemLink = node('a', 'View NFT ↗');
            itemLink.href = explorer(item.address);
            mintStatus.append(itemLink);
          } else showMintStatus('This drawing was claimed with a different name or owner.');
          return;
        }
        await new Promise(resolve => setTimeout(resolve, 3500));
      }
      if (sameAccount()) showMintStatus('Mint not confirmed yet. Check your wallet history and refresh before trying again.');
    } catch (error) {
      if (requested && error?.name !== 'UserRejectsError') {
        submitted = true;
        if (sameAccount()) showMintStatus('Could not verify submission. Check your wallet history and refresh before trying again.');
      } else {
        if (requested && sameAccount()) showMintStatus('');
        if (!draft.open) resume.hidden = false;
        if (sameAccount()) note.textContent = requested ? 'Mint canceled in the wallet.' : error.message;
      }
    } finally {
      working = false;
      if (!sameAccount()) syncDraft();
      else controls();
    }
  });
  syncDraft();
  editName();
}

void openDraft();
void start();
