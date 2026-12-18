import { createReader } from './vimmers-reader.mjs';
import { connectWallet } from './vimmers-wallet.mjs';

import { mintBudget as legacyBudget } from './client.mjs';
import { canvasBudget } from './core-validator.mjs';
export { hasWalletSession } from './vimmers-wallet.mjs';

const config = VIMMER_TON_CONFIG;
export const mintBudget = config.controllerCodeHash ? canvasBudget : legacyBudget;
export const reader = createReader(config);
export const createWallet = (onAccount, onError) => connectWallet(onAccount, onError, config.network);
