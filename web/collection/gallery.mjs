import { createVmsPreview, createVmaPreview } from '../vimmer-preview-core.mjs';

const ui = Object.fromEntries(['network', 'wallet-help', 'wallet-button', 'wallet-note', 'all-items', 'my-items',
  'contract', 'refresh', 'shelf-status', 'drawings', 'more'].map(id => [id, document.getElementById(id)]));
const walletButton = ui['wallet-button'];
const walletNote = ui['wallet-note'];
const all = ui['all-items'];
const mine = ui['my-items'];
const status = ui['shelf-status'];
const { mode, tonModule: moduleUrl } = document.body.dataset;
const mock = mode === 'mock';
const cards = [];
let reader, wallet, account, onlyMine = false;
let cursor = -1n, pending = 0, done = false, busy = false, scanError;
const networkName = network => network === 'testnet' ? 'Testnet' : 'Mainnet';
const explorer = address => `https://${reader.network === 'testnet' ? 'testnet.' : ''}tonviewer.com/${encodeURIComponent(address)}`;
const short = address => `${address.slice(0, 7)}…${address.slice(-4)}`;

function node(tag, text, cls) {
  const element = document.createElement(tag);
  if (text) element.textContent = text;
  if (cls) element.className = cls;
  return element;
}

function addressLink(address) {
  const link = node('a', address);
  link.href = explorer(address);
  return link;
}

function card(item) {
  const li = node('li');
  const stage = node('div', '', 'collection-stage');
  const canvas = node('canvas');
  canvas.width = 480;
  canvas.height = 270;
  canvas.setAttribute('role', 'img');
  canvas.setAttribute('aria-label', `Preview of ${item.handle}`);
  const fallback = node('span', 'Rendering…');
  stage.append(canvas, fallback);
  const info = node('div', '', 'collection-info');
  info.append(node('h3', item.handle));
  const summary = node('p', item.owner ? `Owner · ${short(item.owner)}` : 'Studio sample · not on chain');
  info.append(summary);
  if (item.owner) {
    const details = node('details');
    const fields = node('dl');
    for (const [label, value] of [['Drawing ID (SHA-256)', node('code', item.id)],
      ['Owner', addressLink(item.owner)], ['Item contract', addressLink(item.address)],
      ['VimmerAssembly', node('span', `${item.bytes.length} bytes`)]]) {
      const description = node('dd');
      description.append(value);
      fields.append(node('dt', label), description);
    }
    details.append(node('summary', 'On-chain details'), fields);
    info.append(details);
  }
  li.append(stage, info);
  cards.push({ element: li, ownerKey: item.ownerKey });
  ui.drawings.append(li);
  (async () => {
    try {
      let picture;
      if (item.bytes) {
        picture = await createVmaPreview(canvas, item.bytes);
      } else {
        const source = item.source ?? await fetch(item.sourceUrl).then(response => {
          if (!response.ok) throw new Error('Sample unavailable');
          return response.text();
        });
        picture = await createVmsPreview(canvas, source);
      }
      picture.render();
      fallback.remove();
    } catch {
      canvas.hidden = true;
      fallback.textContent = 'Preview unavailable';
    }
  })();
}

function update() {
  all.setAttribute('aria-pressed', String(!onlyMine));
  mine.setAttribute('aria-pressed', String(onlyMine));
  mine.disabled = !reader || !account?.key;
  let visible = 0;
  for (const { element, ownerKey } of cards) {
    element.hidden = onlyMine && ownerKey !== account.key;
    if (!element.hidden) visible++;
  }
  if (!reader) return;
  ui.more.hidden = done;
  ui.more.disabled = busy;
  ui.more.textContent = busy ? 'Scanning…' : scanError ? 'Retry page' : 'Scan next page ↓';
  ui.refresh.disabled = busy;
  const count = `${visible} ${visible === 1 ? 'drawing' : 'drawings'}`;
  const skipped = pending ? ` ${pending} pending ${pending === 1 ? 'claim' : 'claims'} skipped.` : '';
  if (busy) status.textContent = 'Reading TON… Each page can take a few seconds.';
  else if (scanError) status.textContent = `Could not read the collection. ${scanError} Retry this page or refresh.`;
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
mine.addEventListener('click', () => { if (account?.key) { onlyMine = true; update(); } });
ui.more.addEventListener('click', () => { void scan(); });
ui.refresh.addEventListener('click', () => { void scan(true); });

const wrongNetwork = network => `Wrong network. Select a ${networkName(network)} account in your wallet, then reconnect.`;

function setAccount(next, network) {
  account = next;
  if (!account?.key) onlyMine = false;
  walletButton.textContent = account ? 'Disconnect wallet' : 'Connect wallet';
  walletNote.textContent = account?.key ? `Connected · ${mock ? account.address : short(account.address)}`
    : account?.wrongNetwork ? wrongNetwork(network)
    : account?.invalid ? 'Wallet address or network unavailable.'
    : mock ? 'No wallet connected.' : 'Wallet connection is only used for My items.';
  update();
}

function enableWallet(backend, network) {
  ui.network.textContent = `TON ${networkName(network)}`;
  if (network === 'testnet') {
    const help = ui['wallet-help'];
    help.textContent = 'Select a Testnet account in your wallet before scanning. If Walt in Telegram doesn’t offer Testnet, try the standalone Keeper app.';
    help.hidden = false;
  }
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
    try {
      // Browsing should not contact wallet registries or try to restore a session.
      if (!wallet) {
        walletNote.textContent = 'Opening wallet options…';
        wallet = await backend.createWallet(next => setAccount(next, network), failed);
        if (account) return;
      }
      if (account) await wallet.disconnect();
      else await wallet.open();
    } catch (error) {
      failed(error);
    } finally {
      walletButton.disabled = false;
    }
  });
}

async function start() {
  if (mode !== 'live') {
    walletNote.textContent = mock ? 'No wallet connected.' : 'Wallet connection is unavailable.';
    status.hidden = true;
    [
      { handle: 'vimmy', sourceUrl: '/assets/vimmy.vms' },
      { handle: 'a small diamond', source: 'a(kl)a(jl)a(hj)a(hk)' },
      { handle: 'two rooms', source: "galkahj'gdlgalkahjg" },
    ].forEach(card);
    if (mock) {
      try {
        const development = await import(moduleUrl);
        enableWallet(development, development.network);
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
    ui.contract.hidden = false;
    ui.refresh.hidden = false;
    enableWallet(live, reader.network);
    await scan();
  } catch {
    status.textContent = 'The collection app could not load. Reload to try again.';
  }
}

void start();
