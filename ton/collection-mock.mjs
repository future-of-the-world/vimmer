import { connectWallet } from './collection-wallet.mjs';

export const network = 'testnet';
export const createWallet = (onAccount, onError, loadUi) => connectWallet(onAccount, onError, network, loadUi);
