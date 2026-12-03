import { createReader } from './collection-reader.mjs';
import { connectWallet } from './collection-wallet.mjs';

const config = VIMMER_TON_CONFIG;
export const reader = createReader(config);
export const createWallet = (onAccount, onError) => connectWallet(onAccount, onError, config.network);
