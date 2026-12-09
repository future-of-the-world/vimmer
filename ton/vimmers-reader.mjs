import { Address, beginCell, Cell, Dictionary } from '@ton/core';
import { sha256_sync } from '@ton/crypto';
import { Buffer } from 'buffer';
import { mintAllowance, mintBody, packVma } from './client.mjs';

const noClaim = -1n;
const maxId = (1n << 256n) - 1n;
const nameKey = BigInt(`0x${sha256_sync('name').toString('hex')}`);
const hexId = id => id.toString(16).padStart(64, '0');
const integer = (value, type) => {
  if (type !== 'num' || typeof value !== 'string') throw new Error('Expected a TON stack number');
  return value.startsWith('-') ? -BigInt(value.slice(1)) : BigInt(value);
};
const boc = (value, type) => {
  if (!['cell', 'slice'].includes(type) || typeof value?.bytes !== 'string' || value.bytes.length > 24_000) {
    throw new Error('Invalid TON stack cell');
  }
  return Cell.fromBase64(value.bytes);
};
const codecs = { num: integer, cell: boc, address: (value, type) => boc(value, type).beginParse().loadAddress() };
const stackValue = (stack, index, kind) => {
  const [type, value] = stack[index] ?? [];
  return codecs[kind](value, type);
};
const numberArg = n => ['num', n.toString()];
const cellArg = cell => ['tvm.Cell', cell.toBoc().toString('base64')];

// Same limits as the Vimmer validation policy; reject non-linear or non-byte-aligned data.
export function readDrawing(cell) {
  const bytes = new Uint8Array(8192);
  let count = 0;
  let offset = 0;
  while (cell) {
    if (++count > 66 || cell.isExotic) throw new Error('Invalid drawing cell chain');
    const slice = cell.beginParse();
    const length = slice.remainingBits / 8;
    if (!Number.isInteger(length) || !length || slice.remainingRefs > 1 || offset + length > bytes.length) {
      throw new Error('Invalid drawing cell');
    }
    bytes.set(slice.loadBuffer(length), offset);
    offset += length;
    cell = slice.remainingRefs ? slice.loadRef() : null;
  }
  return bytes.slice(0, offset);
}

function readName(content) {
  const data = content.beginParse();
  if (data.loadUint(8) !== 0) throw new Error('Expected on-chain drawing metadata');
  const field = data.loadDict(Dictionary.Keys.BigUint(256), Dictionary.Values.Cell()).get(nameKey);
  if (!field) throw new Error('Missing drawing name');
  const name = field.beginParse();
  if (name.loadUint(8) !== 0 || name.remainingBits % 8 || name.remainingBits < 8 || name.remainingBits > 512 || name.remainingRefs) {
    throw new Error('Invalid drawing name');
  }
  const handle = name.loadBuffer(name.remainingBits / 8).toString('utf8');
  if (!/^[!-~]{1,64}$/.test(handle)) throw new Error('Invalid drawing handle');
  return handle;
}

export function createReader(config, { fetcher = fetch, wait = ms => new Promise(resolve => setTimeout(resolve, ms)), now = Date.now } = {}) {
  const vimmersContract = Address.parse(config.vimmersAddress);
  const testOnly = config.network === 'testnet';
  const format = address => address.toString({ testOnly, bounceable: false });
  let nextRequest = 0;

  async function get(address, method, stack = []) {
    for (let attempt = 0; ; attempt++) {
      const delay = nextRequest - now();
      if (delay > 0) await wait(delay);
      nextRequest = now() + 1100;
      const response = await fetcher(config.rpc, {
        method: 'POST', credentials: 'omit', redirect: 'error', signal: AbortSignal.timeout(12000),
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ address: address.toRawString(), method, stack }),
      });
      // Pace requests for the public TON Center tier. Retry only explicit rate limits.
      if (response.status === 429 && attempt < 2) {
        nextRequest = now() + 1500 * (attempt + 1);
        continue;
      }
      if (!response.ok) throw new Error(`TON RPC HTTP ${response.status} (${method})`);
      const { ok, result } = await response.json();
      if (!ok || ![0, 1].includes(result?.exit_code) || !Array.isArray(result.stack)) {
        throw new Error(`The contract did not return ${method}`);
      }
      return result.stack;
    }
  }

  const claimStatus = async id => stackValue(await get(vimmersContract, 'claim_status', [numberArg(id)]), 0, 'num');

  async function readItem(id) {
    const args = [numberArg(id)];
    const address = stackValue(await get(vimmersContract, 'get_nft_address_by_index', args), 0, 'address');
    const data = await get(address, 'get_nft_data');
    if (stackValue(data, 0, 'num') !== -1n || stackValue(data, 1, 'num') !== id || !stackValue(data, 2, 'address').equals(vimmersContract)) {
      throw new Error('Item does not match its claim');
    }
    const owner = stackValue(data, 3, 'address');
    const art = stackValue(data, 4, 'cell');
    const bytes = readDrawing(art);
    if (sha256_sync(Buffer.from(bytes)).toString('hex') !== hexId(id)) throw new Error('Drawing does not match its on-chain ID');
    const metadata = await get(vimmersContract, 'get_nft_content', [...args, cellArg(art)]);
    return { id: hexId(id), handle: readName(stackValue(metadata, 0, 'cell')), address: format(address),
      owner: format(owner), ownerKey: owner.toRawString(), bytes };
  }

  async function prepareMint(bytes, handle) {
    if (!/^[a-z][a-z0-9_]{4,31}$/i.test(handle)) {
      throw new Error('Use 5–32 ASCII letters, digits or underscores, starting with a letter.');
    }
    const art = packVma(bytes);
    const id = BigInt(`0x${sha256_sync(Buffer.from(bytes)).toString('hex')}`);
    if (await claimStatus(id) !== 0n) throw new Error('This drawing already has an on-chain claim.');
    const name = beginCell().storeStringTail(handle).endCell();
    const resolved = stackValue(await get(vimmersContract, 'resolve_handle', [cellArg(name)]), 0, 'num');
    if (resolved !== noClaim) throw new Error('This name is already claimed (names are case-insensitive).');
    const version = stackValue(await get(vimmersContract, 'get_policy'), 1, 'num');
    const nameVersion = stackValue(await get(vimmersContract, 'name_policy'), 0, 'num');
    if (!version || !nameVersion) throw new Error('Minting is paused on the contract.');
    const price = stackValue(await get(vimmersContract, 'get_economics'), 0, 'num');
    const body = mintBody(art, { version, nameVersion, price, handle });
    return { id, price, message: {
      address: vimmersContract.toString({ testOnly, bounceable: true }),
      amount: (price + mintAllowance(bytes.length)).toString(),
      payload: body.toBoc().toString('base64'),
    } };
  }

  const confirmedMint = async id => await claimStatus(id) === 2n ? readItem(id) : null;

  async function page(after = noClaim) {
    let cursor = after;
    const items = [];
    let pending = 0;
    // Limit claims scanned, not items returned: a run of pending claims is still pageable.
    for (let i = 0; i < 3; i++) {
      const id = stackValue(await get(vimmersContract, 'next_claim_id', [numberArg(cursor)]), 0, 'num');
      if (id === noClaim) return { items, cursor, pending, done: true };
      if (id <= cursor || id > maxId) throw new Error('Invalid Vimmers cursor');
      cursor = id;
      const status = await claimStatus(id);
      if (status === 1n) {
        pending++;
        continue;
      }
      if (status !== 2n) throw new Error('Claim changed; refresh Vimmers');
      items.push(await readItem(id));
    }
    return { items, cursor, pending, done: false };
  }

  return { page, prepareMint, confirmedMint, address: format(vimmersContract), network: config.network };
}