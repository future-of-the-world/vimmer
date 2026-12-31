import test from 'node:test';
import assert from 'node:assert/strict';
import { Address } from '@ton/core';
import { deploymentHashes } from './contract-releases.mjs';
import { verifiedMintTerms } from './mint-policy.mjs';
import { mintRequest } from '../worker/mint-request.mjs';
import { database } from '../sim/discovery-db.mjs';

const account = n => new Address(0, Buffer.alloc(32, n)).toRawString();
const policy = {
  controller: account(2),
  pricing: account(3),
  validator: account(4),
  route: '1',
  revision: '7',
  years: 100,
  mintFeeNano: '100000000',
  maxUnitNano: '6496300',
};
const config = {
  network: 'testnet',
  vimmersAddress: account(1),
  itemCells: 10,
  mintCode: { item: '0'.repeat(64) },
  mintPolicies: [policy, { ...policy, pricing: account(5), revision: '8', mintFeeNano: '200000000' }],
};
const health = {};
for (const role of ['collection', 'controller', 'pricing', 'validator']) {
  config[role + 'CodeHash'] = deploymentHashes[role];
  health[role] = { hash: deploymentHashes[role], status: 'active' };
}
const snapshot = { ...policy, health, rate: { bit: '0', cell: '135' }, paused: false, draining: false, retired: false };

test('a review must match one complete staged release, not fields from different releases', () => {
  const terms = verifiedMintTerms(config, snapshot, 100, 129);
  assert.equal(terms.unit, 6496300n);
  assert.equal(terms.mintFee, 100000000n);
  const next = verifiedMintTerms(config, { ...snapshot, ...config.mintPolicies[1] }, 100, 100);
  assert.equal(next.pricing.toRawString(), account(5));
  assert.equal(next.mintFee, 200000000n);
  assert.throws(() => verifiedMintTerms(config, snapshot, 100, 130), /Stale/);
  for (const change of [
    { pricing: account(5) },
    { controller: account(7) },
    { validator: account(9) },
    { years: 101 },
    { mintFeeNano: '999999999' },
    { revision: '8' },
    { rate: { bit: '0', cell: '136' } },
    { paused: true },
    { draining: true },
    { retired: true },
    { health: { ...health, pricing: { status: 'active', hash: '0'.repeat(64) } } },
  ]) {
    assert.throws(() => verifiedMintTerms(config, { ...snapshot, ...change }, 100, 100));
  }
});

test('drawing and name availability and quote freshness come from D1 alone', async t => {
  const db = database(t);
  const now = Math.floor(Date.now() / 1000);
  const review = async () =>
    (await mintRequest(config, db, { operation: 'review', id: '1'.repeat(64), handle: 'moon' })).json();
  assert.equal((await review()).mintCode, 'MINT_PAUSED');
  db.prepare('INSERT INTO live_status VALUES(1,?,?,1,?,?)')
    .bind('testnet:' + account(1), now, now, JSON.stringify(snapshot))
    .run();
  assert.equal((await review()).observed, now);
  db.prepare("INSERT INTO registered_items(id,name,registered_lt) VALUES(?,'MOON','1')").bind('2'.repeat(64)).run();
  assert.equal((await review()).mintCode, 'NAME_CLAIMED');
  db.prepare("INSERT INTO registered_items(id,registered_lt) VALUES(?,'2')").bind('1'.repeat(64)).run();
  assert.equal((await review()).mintCode, 'DRAWING_CLAIMED');
});
