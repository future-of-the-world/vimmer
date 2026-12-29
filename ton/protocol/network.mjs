import { Address } from '@ton/core';

const networks = [
  { name: 'testnet', chain: '-3', testOnly: true, origin: 'https://testnet.toncenter.com' },
  { name: 'mainnet', chain: '-239', testOnly: false, origin: 'https://toncenter.com' },
];

export function tonNetwork(name) {
  const network = networks.find(entry => entry.name === name);
  if (!network) throw Error('Unsupported TON network: set VIMMER_TON_NETWORK to testnet or mainnet');
  return network;
}

export const networkForChain = chain => networks.find(entry => entry.chain === chain);

export function collectionAddress(value, network) {
  if (Address.isFriendly(value) && Address.parseFriendly(value).isTestOnly !== network.testOnly) {
    throw Error('Collection address does not match VIMMER_TON_NETWORK');
  }
  const address = Address.parse(value);
  if (address.workChain !== 0) throw Error('Use a basechain collection address');
  return address;
}

// A public getter can be overridden. Index and deployment checks always use
// the selected chain's TON Center, not an arbitrary host from the web bundle.
export function publicRpc(network, endpoint) {
  const rpc = new URL(endpoint ?? network.origin + '/api/v2/runGetMethod');
  if (rpc.protocol !== 'https:' || rpc.username || rpc.password || rpc.search || rpc.hash) {
    throw Error('VIMMER_TON_RPC must be a public HTTPS endpoint without credentials or query parameters');
  }
  const host = rpc.hostname.replace(/\.$/, '');
  if (networks.some(entry => new URL(entry.origin).hostname === host && entry.name !== network.name)) {
    throw Error('TON Center RPC does not match VIMMER_TON_NETWORK');
  }
  return rpc.href;
}
