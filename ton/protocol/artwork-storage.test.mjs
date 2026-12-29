import test from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { beginCell, Cell, contractAddress, Dictionary, toNano } from '@ton/core';
import { runTolkCompiler } from '@ton/tolk-js';
import { createChain } from '../sim/chain.mjs';
import { snake as page } from './drawing-validator.mjs';
const pageSize = 192 * 127; // historical multipart baseline

// Isolate the storage/transport delta. Use the same tiny contract, payload
// and wallet for each run. Actual mint fees are measured in mint-controller.
const store = `
struct Store { owner:address; data:cell }
fun onInternalMessage(in: InMessage) {
    var d = Store.fromCell(contract.getData());
    assert (d.owner == in.senderAddress) throw 413;
    if (in.body.isEmpty()) { return; }
    var s = in.body;
    if (s.loadBool()) { d.owner = s.loadAddress(); }
    else { d.data = s.loadRef(); }
    contract.setData(d.toCell());
}
get fun read():cell { return Store.fromCell(contract.getData()).data; }
`;

function layout(bytes, width) {
  if (width === 'snake') return page(bytes);
  if (width === 'tree') {
    let level = [];
    for (let at = 0; at < bytes.length; at += 127) level.push(page(bytes.subarray(at, at + 127)));
    while (level.length > 1) {
      const next = [];
      for (let at = 0; at < level.length; at += 4) {
        const node = beginCell();
        for (const leaf of level.slice(at, at + 4)) node.storeRef(leaf);
        next.push(node.endCell());
      }
      level = next;
    }
    return level[0];
  }
  const dict = Dictionary.empty(Dictionary.Keys.Uint(16), Dictionary.Values.Cell());
  for (let at = 0; at < bytes.length; at += width) dict.set(at / width, page(bytes.subarray(at, at + width)));
  return beginCell().storeDict(dict).endCell();
}

test('storage benchmark: compare delivery fees, cells, depth, gas and annual rent', async t => {
  const compiled = await runTolkCompiler({ entrypointFileName: 'store.tolk', fsReadCallback: () => store });
  assert.equal(compiled.status, 'ok', compiled.message);
  const chain = await createChain();
  chain.now = 1900000000;
  const owner = await chain.treasury('owner'),
    buyer = await chain.treasury('buyer');
  const init = {
    code: Cell.fromBase64(compiled.codeBoc64),
    data: beginCell().storeAddress(owner.address).storeRef(beginCell()).endCell(),
  };
  const to = contractAddress(0, init);
  await owner.send({ to, init, value: toNano('1') });
  const snapshot = chain.snapshot();
  const send = async body => {
    const { transactions } = await owner.send({ to, body, value: toNano('1') });
    const tx = transactions.find(t => t.inMessage?.info.dest.equals(to));
    assert(!tx.description.aborted);
    return { tx, fees: transactions.reduce((sum, t) => sum + t.totalFees.coins, 0n) };
  };
  for (const size of [8192, 49152]) {
    const bytes = Buffer.concat(
      Array.from({ length: size / 32 }, (_, i) =>
        createHash('sha256')
          .update('part:' + i)
          .digest(),
      ),
    );
    const costs = new Map();
    for (const width of ['snake', 'tree', 127, 4096, 8192, 16384, pageSize]) {
      const root = layout(bytes, width);
      // A 388-deep single snake overflows this sandbox's Wasm stack.
      if (root.depth() > 210) {
        t.diagnostic(`${size} ${width}: depth ${root.depth()}, not executed`);
        continue;
      }
      await chain.loadFrom(snapshot);
      const put = await send(beginCell().storeBit(false).storeRef(root).endCell());
      const { cells } = (await chain.getContract(to)).account.account.storageStats.used;
      const read = await chain.runGetMethod(to, 'read');
      assert(read.stackReader.readCell().equals(root));
      chain.now += 365 * 86400;
      const transfer = await send(beginCell().storeBit(true).storeAddress(buyer.address).endCell());
      costs.set(width, put.fees);
      t.diagnostic(
        `${size} ${width}: cells=${cells} depth=${root.depth()} txFees=${put.fees} ` +
          `gas(write/read/transfer)=${put.tx.description.computePhase.gasUsed}/${read.gasUsed}/${transfer.tx.description.computePhase.gasUsed} ` +
          `rent=${transfer.tx.description.storagePhase.storageFeesCollected}`,
      );
    }
    assert(costs.get(pageSize) <= costs.get(8192));
    assert(costs.get(pageSize) < costs.get('tree'));
    assert(costs.get(pageSize) < costs.get(127));
  }
});
