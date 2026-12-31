// The configuration a chain runs on is the configuration its TVM sees: a
// contract reads parameters 8, 23 and 43 back through c7 under every chain the
// suite uses, so "the live version" and "the actual network" are checked
// facts rather than labels on the config cell.
import test from 'node:test';
import assert from 'node:assert/strict';
import { beginCell, Cell, contractAddress, toNano } from '@ton/core';
import { runTolkCompiler } from '@ton/tolk-js';
import { createChain, chainConfig, chainConfigs } from './chain.mjs';
import { economicConfig, liveGlobalVersion, describeConfig } from './network-fees.mjs';

const source = `
fun onInternalMessage(in: InMessage) {}
get fun parameters(): (cell, cell, cell) {
    return (blockchain.configParam(8)!, blockchain.configParam(23)!, blockchain.configParam(43)!)
}
`;

test('every chain the suite uses runs at the live version with the expected block limits', async t => {
  const compiled = await runTolkCompiler({ entrypointFileName: 'parameters.tolk', fsReadCallback: () => source });
  assert.equal(compiled.status, 'ok', compiled.message);
  const code = Cell.fromBase64(compiled.codeBoc64);
  const soft = {};
  for (const name of chainConfigs) {
    const config = chainConfig(name),
      expected = economicConfig(config);
    const chain = await createChain(name);
    chain.now = 1900000000;
    const owner = await chain.treasury('owner');
    const init = { code, data: beginCell().endCell() },
      to = contractAddress(0, init);
    const { transactions } = await owner.send({ to, init, value: toNano('1') });
    for (const tx of transactions) assert(!tx.description.aborted, 'deploy');
    const { stackReader } = await chain.runGetMethod(to, 'parameters');
    const p8 = stackReader.readCell().beginParse(),
      p23 = stackReader.readCell().beginParse();
    const sizes = stackReader.readCell().beginParse();
    assert.equal(sizes.loadUint(8), 2);
    sizes.skip(160);
    assert.equal(sizes.loadUint(32), expected.maxAccountCells);
    assert.equal(p8.loadUint(8), 0xc4, 'global version tag');
    const version = p8.loadUint(32),
      capabilities = p8.loadUintBig(64);
    // block_limits#5d then bytes, gas and lt, each block_limit_size#c3.
    assert.equal(p23.loadUint(8), 0x5d, 'block limits tag');
    const group = () => {
      assert.equal(p23.loadUint(8), 0xc3);
      return { underload: p23.loadUint(32), soft: p23.loadUint(32), hard: p23.loadUint(32) };
    };
    group();
    const gas = group();
    group();
    const gasSoft = gas.soft;
    t.diagnostic(describeConfig(config, { label: `${name} as seen by the TVM` }));
    assert.equal(version, liveGlobalVersion[name === 'bundled' ? 'mainnet' : name], `${name}: TVM global version`);
    assert.equal(capabilities, expected.global.capabilities, `${name}: capabilities`);
    assert.equal(gasSoft, expected.block.gas.soft, `${name}: block gas soft limit`);
    soft[name] = gasSoft;
  }
  assert.equal(soft.bundled, soft.mainnet, 'the bundled config carries mainnet block limits');
  t.diagnostic(`block gas soft limits: ${JSON.stringify(soft)}`);
});
