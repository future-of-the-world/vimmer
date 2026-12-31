// Every sandbox chain in the suite is created here, so the same tests run
// against the bundled config raised to the live protocol version and, when
// VIMMER_TON_CONFIG names a network, against that network's actual
// configuration (npm test runs all three; see suite.mjs).
import { Cell } from '@ton/core';
import { Blockchain, setGlobalVersion } from '@ton/sandbox';
import { bundledConfig, liveConfig, liveGlobalVersion } from './network-fees.mjs';

export const chainConfigs = Object.freeze(['bundled', 'testnet', 'mainnet']);

export function chainConfig(name = process.env.VIMMER_TON_CONFIG ?? 'bundled') {
  if (!chainConfigs.includes(name)) throw Error(`Set VIMMER_TON_CONFIG to ${chainConfigs.join(', ')}`);
  if (name === 'bundled') return setGlobalVersion(bundledConfig, liveGlobalVersion.mainnet);
  return Cell.fromBase64(liveConfig(name).boc);
}

export async function createChain(name = process.env.VIMMER_TON_CONFIG ?? 'bundled') {
  return Blockchain.create({ config: chainConfig(name) });
}
