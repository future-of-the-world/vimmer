import { Address } from '@ton/core';
import { build } from 'esbuild';
import { fileURLToPath } from 'node:url';

const [outfile, mode] = process.argv.slice(2);
if (!['mock', 'live'].includes(mode)) throw new Error('Expected a mock or live Vimmers build');

function liveConfig() {
  // This configuration is public: never put an API key here.
  const { VIMMER_TON_VIMMERS_ADDRESS, VIMMER_TON_NETWORK: network, VIMMER_TON_RPC } = process.env;
  if (network !== 'mainnet' && network !== 'testnet') {
    throw new Error('Set VIMMER_TON_NETWORK to mainnet or testnet');
  }
  if (!VIMMER_TON_VIMMERS_ADDRESS) throw new Error('Set VIMMER_TON_VIMMERS_ADDRESS to the deployed Vimmers contract');
  const address = Address.parse(VIMMER_TON_VIMMERS_ADDRESS);
  if (network === 'mainnet' && Address.isFriendly(VIMMER_TON_VIMMERS_ADDRESS) && Address.parseFriendly(VIMMER_TON_VIMMERS_ADDRESS).isTestOnly) {
    throw new Error('A Testnet-only Vimmers address cannot be used on mainnet');
  }
  const host = network === 'testnet' ? 'testnet.toncenter.com' : 'toncenter.com';
  const rpc = new URL(VIMMER_TON_RPC ?? `https://${host}/api/v2/runGetMethod`);
  if (rpc.protocol !== 'https:' || rpc.username || rpc.password || rpc.search || rpc.hash) {
    throw new Error('VIMMER_TON_RPC must be a public HTTPS runGetMethod endpoint without credentials or query parameters');
  }
  if (['testnet.toncenter.com', 'toncenter.com'].includes(rpc.hostname) && rpc.hostname !== host) {
    throw new Error('TON Center RPC does not match VIMMER_TON_NETWORK');
  }
  return { network, rpc: rpc.href, vimmersAddress: address.toRawString() };
}

await build({
  absWorkingDir: fileURLToPath(new URL('.', import.meta.url)),
  entryPoints: [`vimmers-${mode}.mjs`],
  outfile,
  bundle: true,
  minify: true,
  format: 'esm',
  target: 'es2022',
  legalComments: 'inline',
  inject: ['./vimmers-buffer.mjs'],
  define: mode === 'live' ? { VIMMER_TON_CONFIG: JSON.stringify(liveConfig()) } : {},
});
