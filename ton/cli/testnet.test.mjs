import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { execFileSync } from 'node:child_process';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { Address, Cell, loadStateInit, toNano } from '@ton/core';
import { createChain } from '../sim/chain.mjs';
import { plan } from './testnet.mjs';
import { createHash } from 'node:crypto';
import { offerKey } from '../protocol/client.mjs';
import { mintAllowance, mintBody, packVma } from '../sim/historical-mint-fixture.mjs';
import { createReader } from '../chain/vimmers-reader.mjs';

test('external mainnet configuration builds a gallery from an unsigned deployment plan', t => {
  const cwd = new URL('.', import.meta.url);
  const dir = mkdtempSync(join(tmpdir(), 'vimmer-mainnet-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const env = { ...process.env, VIMMER_TON_NETWORK: 'mainnet' };
  delete env.VIMMER_TON_RPC;
  const run = (...args) => execFileSync(process.execPath, args, { env, cwd, encoding: 'utf8', stdio: 'pipe' });
  const address = seed => new Address(0, Buffer.alloc(32, seed)).toString();
  const plan = JSON.parse(run('testnet.mjs', 'deploy', address(1), address(2)));
  assert.equal(plan.transaction.network, '-239');
  assert.equal(plan.transaction.messages.length, 2);
  env.VIMMER_TON_VIMMERS_ADDRESS = plan.contracts.collection.address;
  const bundle = join(dir, 'gallery.mjs');
  run('../build/build-vimmers.mjs', bundle);
  const header = /^const VIMMER_TON_CONFIG = (.+);\n/.exec(readFileSync(bundle, 'utf8'));
  const config = JSON.parse(header[1]);
  assert.equal(config.network, 'mainnet');
  assert.equal(config.rpc, 'https://toncenter.com/api/v2/runGetMethod');
  assert.equal(config.vimmersAddress, Address.parse(env.VIMMER_TON_VIMMERS_ADDRESS).toRawString());
  env.VIMMER_TON_RPC = 'https://testnet.toncenter.com/api/v2/runGetMethod';
  assert.throws(() => run('../build/build-vimmers.mjs', bundle), /does not match/);
});

test('offline plans rotate the historical validator and replay a funded sale', async () => {
  const net = await createChain();
  const [payer, admin, buyer, treasury] = await Promise.all(
    ['payer', 'admin', 'buyer', 'treasury'].map(n => net.treasury(n)),
  );
  const str = account => account.address.toString();
  async function replay(wallet, args) {
    const { contracts, transaction } = await plan(args);
    assert.equal(transaction.network, '-3');
    for (const msg of transaction.messages) {
      assert(Address.parseFriendly(msg.address).isTestOnly);
      const tx = await wallet.send({
        to: Address.parse(msg.address),
        value: BigInt(msg.amount),
        init: msg.stateInit ? loadStateInit(Cell.fromBase64(msg.stateInit).beginParse()) : undefined,
        body: msg.payload ? Cell.fromBase64(msg.payload) : undefined,
      });
      for (const trx of tx.transactions) assert.equal(trx.description.aborted, false);
    }
    return contracts;
  }
  const targets = await replay(payer, ['deploy', str(treasury), str(admin)]);
  const collection = targets.collection.address;
  const fresh = await plan(['deploy', str(treasury), str(admin), '2']);
  assert.notEqual(fresh.contracts.collection.address, collection);
  await replay(admin, ['nominate-admin', collection, str(payer)]);
  await replay(payer, ['accept-admin', collection]);
  await replay(payer, ['config', collection, str(treasury), '0.75', '0.02', '500', '0', '0']);
  await assert.rejects(plan(['deploy-validator', '2', '../validator-v1']), /validator entry name/);
  const replacement = await replay(buyer, ['deploy-validator', '2', 'validator-v1']);
  assert.deepEqual(Object.keys(replacement), ['validator']);
  assert.equal(replacement.validator.address, fresh.contracts.validator.address);
  await replay(payer, ['set-validator', collection, replacement.validator.address]);
  // Seed the frozen contract directly. No client command creates these mints.
  const bytes = Buffer.from('564d410100000000', 'hex');
  const drawingId = '0x' + createHash('sha256').update(bytes).digest('hex');
  await payer.send({
    to: Address.parse(collection),
    value: toNano('0.75') + mintAllowance(bytes.length),
    body: mintBody(packVma(bytes), { revision: 2n, handle: 'First_Dot' }),
  });
  const get = async (target, method, args = []) =>
    (await net.runGetMethod(Address.parse(target), method, args)).stackReader;
  const args = [{ type: 'int', value: BigInt(drawingId) }];
  assert.equal((await get(collection, 'claim_status', args)).readNumber(), 2);
  assert((await get(collection, 'get_validator')).readAddress().equals(Address.parse(replacement.validator.address)));
  const item = (await get(collection, 'get_nft_address_by_index', args)).readAddress();
  const offers = (await plan(['offer', collection, drawingId, '11', '0', '2', '1', '0.02'])).transaction.messages;
  assert.equal(offers[0].amount, toNano('1.14').toString());
  await replay(buyer, ['offer', collection, drawingId, '11', '0', '2', '1', '0.02']);
  await replay(payer, ['set-validator', collection, targets.validator.address]);
  const key = offerKey(buyer.address, {
    nonce: 11n,
    epoch: 0n,
    price: toNano('1'),
    saleBps: 500,
    treasury: treasury.address,
  });
  await replay(payer, ['accept', item.toString(), key.toString()]);
  const market = await get(item.toString(), 'get_market');
  assert(market.readAddress().equals(buyer.address));
  assert.equal(market.readBigNumber(), 1n);
  assert.equal(market.readBigNumber(), 0n);
  assert.equal(market.readBigNumber(), key);
  await assert.rejects(plan(['config', collection, str(treasury), '1', '0.02', '10001', '0', '0']), /basis points/);

  // Adapt Sandbox's TVM stack to the RPC response shape. The gallery reader and
  // wallet message codecs are real, rather than a second mock contract.
  const reader = createReader(
    { vimmersAddress: collection, network: 'testnet', rpc: 'https://rpc.invalid' },
    {
      // This fixture alone uses the frozen market contract's original ID.
      drawingId: bytes => createHash('sha256').update(bytes).digest(),
      wait: async () => {},
      fetcher: async (_url, { body }) => {
        const { address, method, stack } = JSON.parse(body);
        const params = stack.map(([type, arg]) =>
          type === 'num' ? { type: 'int', value: BigInt(arg) } : { type: 'cell', cell: Cell.fromBase64(arg) },
        );
        const result = await net.runGetMethod(Address.parse(address), method, params);
        return Response.json({
          ok: true,
          result: {
            exit_code: result.exitCode,
            stack: result.stack.map(x =>
              x.type === 'int' ? ['num', x.value.toString()] : [x.type, { bytes: x.cell.toBoc().toString('base64') }],
            ),
          },
        });
      },
    },
  );
  const drawing = await reader.confirmedMint(BigInt(drawingId));
  assert.equal(drawing.handle, 'First_Dot');
  assert.equal(drawing.ownerKey, buyer.address.toRawString());
  const postSale = await reader.market(drawing);
  assert.equal(postSale.lastSale, key);
  const quote = await reader.prepareOffer(drawing, payer.address.toRawString(), toNano('3'));
  assert.equal(quote.saleFee, toNano('0.15'));
  async function sendMessage(wallet, message) {
    const result = await wallet.send({
      to: Address.parse(message.address),
      value: BigInt(message.amount),
      body: Cell.fromBase64(message.payload),
    });
    for (const tx of result.transactions) assert.equal(tx.description.aborted, false);
  }
  await sendMessage(payer, quote.message);
  const page = await reader.offerPage(drawing);
  assert.equal(page.done, true);
  assert.equal(page.offers.length, 1);
  assert.equal(page.offers[0].key, quote.key);
  assert.equal(page.offers[0].saleFee, toNano('0.15'));
  await sendMessage(payer, reader.prepareOfferAction(drawing, quote.key, false));
  assert.equal(await reader.getOffer(drawing, quote.key), null);
});
