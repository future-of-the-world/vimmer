import { connectWallet } from './vimmers-wallet.mjs';

export { hasWalletSession } from './vimmers-wallet.mjs';

export const network = 'testnet';
export const createWallet = (onAccount, onError, loadUi) => connectWallet(onAccount, onError, network, loadUi);
