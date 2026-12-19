// Approval is by compiled code, not source revision or deployment order.
// The layout determines where to encode a new instance in StateInit.
export const collectionHash = '72f0e0caf155fa8c4eaeea266b64f3be76f1b6a1cfd4105ca28f615338bae8bb';
const implementations = [
  {
    collection:collectionHash,
    controller:'a9b8f2fdbc238a268b3e6ca18817288f64091be7fb782793c878b10ba4f08c8e',
    validator:'ffb4b8c0e7a2af5e1345bb64e5e199d12b3ff997f1afc155c0bc861f6ecb6337',
    pricing:'9b1fa960522eaa021a86ad818cd797aba8b4e4cff9580a461b7669e56bf6d3a0',
    instanceField:false,
  },
  {
    collection:collectionHash,
    controller:'46a9a69869c94e210ec09ce70a6004e9e9c7b96ef08d9c6b7ce2d1f33965acc6',
    validator:'ffd443d733480d568c008510971b97548e5610a560b168d26068aca01a40f529',
    pricing:'5b5e28dc3323687b83f3abc6f5d5fefe3e267ae6e4bd2012754d3551c153de46',
    instanceField:true,
  },
  {
    collection:collectionHash,
    controller:'f85f1df305bd346193b46d9a1b3a9000e2ce1fa4e29dbf5eabbdf8acca795a6d',
    validator:'f64014be40acdb7d9333cf53e5d6a5252aa37236503f17ca1c9ccb49444bdbfd',
    pricing:'5b5e28dc3323687b83f3abc6f5d5fefe3e267ae6e4bd2012754d3551c153de46',
    instanceField:true,
    recovery:true,
  },
  {
    collection:collectionHash,
    controller:'6cfa4a1eedd129262b7bb7848272d9da909cb333d3d7e8e1b2b6134af85dff12',
    validator:'f64014be40acdb7d9333cf53e5d6a5252aa37236503f17ca1c9ccb49444bdbfd',
    pricing:'e65402324ed4d3adfebc9208a1b7860cb26e087e6a03a19cde9464458cc5d75a',
    instanceField:true,
    recovery:true,
    receipts:true,
  },
  {
    collection:collectionHash,
    controller:'a00a8611305b5ec21ab2de70b8119e18df1929ed5b3c82fbb6913b1793336edc',
    validator:'f64014be40acdb7d9333cf53e5d6a5252aa37236503f17ca1c9ccb49444bdbfd',
    pricing:'e65402324ed4d3adfebc9208a1b7860cb26e087e6a03a19cde9464458cc5d75a',
    instanceField:true,
    recovery:true,
    receipts:true,
    bindsTemplate:true,
  },
  {
    collection:collectionHash,
    controller:'9036da1e6f61b394ba3f7a165c466f710edb54b7aa870936d2dc9661efb9abcf',
    validator:'5e9d2d0acf2c0fe99df2d9b5d7d1e701ea3ee90d79042c881c900dd141366c1c',
    pricing:'add45737676cad71f74b6e3300ae07174bac202056161eab6feff21ca28554d9',
    instanceField:true,
    recovery:true,
    receipts:true,
    bindsTemplate:true,
    settlement:true,
  },
];

export function bindsTemplate(controller) {
  return implementations.some(entry=>entry.bindsTemplate && entry.controller===controller);
}

export function approvedService(role,hash) {
  return implementations.some(entry=>entry.collection===collectionHash && entry[role]===hash);
}

// Independent rotations need not share an instance or release. Do not
// silently remove a Controller's receipt or worker recovery capability.
export function checkPeer(controller,role,hash) {
  const issuer = implementations.find(entry=>entry.controller===controller);
  const feature = role==='pricing' ? 'receipts' : 'recovery';
  if (!issuer || !implementations.some(entry=>entry[role]===hash &&
      entry.settlement===issuer.settlement && (!issuer[feature] || entry[feature]))) {
    throw Error('Incompatible '+role+' implementation');
  }
}

export function supportsReceipts(controller,pricing) {
  return implementations.some(entry=>entry.receipts && entry.controller===controller && entry.pricing===pricing);
}

export function serviceLayout(collection,hashes) {
  const match = implementations.find(entry=>entry.collection===collection &&
    ['controller','pricing','validator'].every(role=>entry[role]===hashes[role]));
  if (!match) throw Error('Unapproved service implementation');
  return {instanceField:match.instanceField,recovery:!!match.recovery,settlement:!!match.settlement};
}

export function acceptsService(config,role,hash) {
  const expected = config[role+'CodeHash'];
  if (config.network!=='testnet') return hash===expected;
  return config.collectionCodeHash===collectionHash && approvedService(role,expected) && approvedService(role,hash);
}
