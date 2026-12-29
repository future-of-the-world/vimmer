// Fetch only public chain configuration; emulation and signing stay local.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { Cell, Dictionary } from '@ton/core';

const network = process.argv[2];
assert(['mainnet', 'testnet'].includes(network));
const host = network === 'mainnet' ? 'toncenter.com' : 'testnet.toncenter.com';
const response = JSON.parse(
  execFileSync(
    'curl',
    ['-q', '-fsS', '--max-time', '20', '-H', 'Cache-Control: no-cache', `https://${host}/api/v2/getConfigAll`],
    { encoding: 'utf8' },
  ),
);
assert.equal(response.ok, true);
const boc = response.result.config.bytes;
const config = Dictionary.loadDirect(Dictionary.Keys.Int(32), Dictionary.Values.Cell(), Cell.fromBase64(boc));
const global = config.get(8).beginParse();
assert.equal(global.loadUint(8), 0xc4);
const version = global.loadUint(32);
const capabilities = global.loadUintBig(64).toString(16);
global.endParse();
process.stdout.write(JSON.stringify({ version, capabilities, boc }));
