import { createReader } from '../chain/vimmers-reader.mjs';
import { connectWallet } from './vimmers-wallet.mjs';

export { canvasBudget as mintBudget } from '../protocol/drawing-validator.mjs';
export { hasWalletSession } from './vimmers-wallet.mjs';

const config = VIMMER_TON_CONFIG;
export const reader = drawingId => createReader(config,{drawingId});
export const createWallet = (onAccount, onError) => connectWallet(onAccount, onError, config.network);
