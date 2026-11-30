import { Address } from '@ton/core';
import { createReader } from './collection-reader.mjs';

const config = VIMMER_TON_CONFIG;
export const reader = createReader(config);

export async function createWallet(onAccount, onError) {
  const { TonConnectUI } = await import('@tonconnect/ui');
  const chain = config.network === 'testnet' ? '-3' : '-239';
  const ui = new TonConnectUI({
    manifestUrl: new URL('/collection/tonconnect-manifest.json', location.origin).href,
    analytics: { mode: 'off' },
  });
  ui.setConnectionNetwork(chain);
  function sync(account) {
    if (!account) return onAccount(null);
    if (account.chain !== chain) return onAccount({ wrongNetwork: true });
    try {
      const address = Address.parse(account.address);
      onAccount({ key: address.toRawString(), address: address.toString({ testOnly: chain === '-3', bounceable: false }) });
    } catch {
      onAccount({ invalid: true });
    }
  }
  ui.onStatusChange(wallet => sync(wallet?.account), onError);
  await ui.connectionRestored;
  sync(ui.account);
  return {
    open: () => ui.openModal(),
    disconnect: () => ui.disconnect(),
  };
}
