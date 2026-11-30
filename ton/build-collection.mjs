import { Address } from '@ton/core';
import { build } from 'esbuild';
import { fileURLToPath } from 'node:url';

// Opt-in from the site build. This configuration is public: never put an API key here.
const { VIMMER_TON_COLLECTION, VIMMER_TON_NETWORK, VIMMER_TON_RPC } = process.env;
const network = VIMMER_TON_NETWORK;
if (network !== 'mainnet' && network !== 'testnet') {
  throw new Error('Set VIMMER_TON_NETWORK to mainnet or testnet');
}
if (!VIMMER_TON_COLLECTION) throw new Error('Set VIMMER_TON_COLLECTION to the deployed Vimmer collection');
const address = Address.parse(VIMMER_TON_COLLECTION);
if (network === 'mainnet' && Address.isFriendly(VIMMER_TON_COLLECTION) && Address.parseFriendly(VIMMER_TON_COLLECTION).isTestOnly) {
  throw new Error('A testnet-only collection address cannot be used on mainnet');
}
const host = network === 'testnet' ? 'testnet.toncenter.com' : 'toncenter.com';
const rpc = new URL(VIMMER_TON_RPC ?? `https://${host}/api/v2/runGetMethod`);
if (rpc.protocol !== 'https:' || rpc.username || rpc.password || rpc.search || rpc.hash) {
  throw new Error('VIMMER_TON_RPC must be a public HTTPS runGetMethod endpoint without credentials or query parameters');
}
if (['testnet.toncenter.com', 'toncenter.com'].includes(rpc.hostname) && rpc.hostname !== host) {
  throw new Error('TON Center RPC does not match VIMMER_TON_NETWORK');
}

await build({
  absWorkingDir: fileURLToPath(new URL('.', import.meta.url)),
  entryPoints: ['collection-live.mjs'],
  outfile: process.argv[2],
  bundle: true,
  minify: true,
  format: 'esm',
  target: 'es2022',
  legalComments: 'inline',
  inject: ['./collection-buffer.mjs'],
  define: {
    VIMMER_TON_CONFIG: JSON.stringify({ network, rpc: rpc.href, collection: address.toRawString() }),
  },
});
