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
  // Only expose wallet identity and connection controls, not signing APIs.
  return {
    open: () => ui.openModal(),
    disconnect: () => ui.disconnect(),
  };
}
