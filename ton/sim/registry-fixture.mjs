import { registryLookup } from '../protocol/collection-registry.mjs';
import { code } from '../cli/testnet.mjs';

export const [initializer, page] = await Promise.all(['mint/initializer', 'mint/page'].map(code));

export function lookup(chain, collection, key, name = false) {
  return registryLookup(
    async (address, method, args) => {
      const { stackReader: s } = await chain.runGetMethod(
        address,
        method,
        args.map(value => ({ type: 'int', value })),
      );
      const data = [s.readBigNumber(), s.readBigNumber()];
      if (method === 'get_registry') data.push(s.readAddress());
      return data;
    },
    collection,
    key,
    name,
  );
}
