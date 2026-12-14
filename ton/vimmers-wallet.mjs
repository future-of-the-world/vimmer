import { Address } from '@ton/core';

const networks = { '-239': 'mainnet', '-3': 'testnet' };

export function hasWalletSession() {
  // Match the pinned TON Connect SDK's storage key so existing sessions can resume.
  // Leave the contents and session validation to the SDK.
  try {
    return !!globalThis.localStorage.getItem('ton-connect-storage_bridge-connection');
  } catch {
    return false;
  }
}

export function walletAccount(account, network) {
  if (!account) return null;
  const actual = networks[account.chain];
  if (!actual) return { invalid: true };
  if (network && actual !== network) return { wrongNetwork: true };
  let address;
  try {
    address = Address.parse(account.address);
  } catch {
    return { invalid: true };
  }
  return {
    key: address.toRawString(),
    address: address.toString({ testOnly: actual === 'testnet', bounceable: false }),
    network: actual,
  };
}

export async function connectWallet(onAccount, onError, network, loadUi = () => import('@tonconnect/ui')) {
  const { TonConnectUI } = await loadUi();
  const ui = new TonConnectUI({
    manifestUrl: new URL('/tonconnect-manifest.json', location.origin).href,
    analytics: { mode: 'off' },
    widgetRootId: 'tc-widget-root',
  });
  if (network) ui.setConnectionNetwork(network === 'testnet' ? '-3' : '-239');
  const sync = account => onAccount(walletAccount(account, network));
  let restorationFailed = false;
  ui.onStatusChange(wallet => sync(wallet?.account), error => {
    restorationFailed = true;
    onError(error);
  });
  await ui.connectionRestored;
  // Don't replace a network rejection with an ordinary disconnected notice.
  if (ui.account || !restorationFailed) sync(ui.account);
  function send(message, expectedKey, { validUntil = Math.floor(Date.now() / 1000) + 300, onRequestSent } = {}) {
    const current = walletAccount(ui.account, network);
    if (ui.connected === false || current?.network !== 'testnet' || current.key !== expectedKey) {
      throw new Error('The active testnet wallet changed. Review the transaction again.');
    }
    // TON Connect's redirect callback is a no-op for QR and injected sessions.
    // Keep its standard prompts there, and for offers without a mint dialog.
    const session = ui.wallet;
    const canRedirect = onRequestSent && session?.universalLink &&
      ['universal-link', 'custom-deeplink'].includes(session.openMethod);
    return ui.sendTransaction({
      network: '-3', from: current.key, validUntil, messages: [message],
    }, canRedirect ? { modals: [], notifications: ['error'], onRequestSent }
      : { onRequestSent: onRequestSent && (() => onRequestSent()) });
  }
  return { open: () => ui.openModal(), disconnect: () => ui.disconnect(), send };
}
