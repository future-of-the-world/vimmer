// Approval is by compiled code, not source revision or deployment order.
// The layout determines where to encode a new instance in StateInit.
export const collectionHash = '72f0e0caf155fa8c4eaeea266b64f3be76f1b6a1cfd4105ca28f615338bae8bb';
const services = {
  collection:collectionHash,
  controller:'9036da1e6f61b394ba3f7a165c466f710edb54b7aa870936d2dc9661efb9abcf',
  pricing:'add45737676cad71f74b6e3300ae07174bac202056161eab6feff21ca28554d9',
  strokes:8192,
  instanceField:true,
  recovery:true,
  receipts:true,
  bindsTemplate:true,
  settlement:true,
};
const implementations = [
  {...services,validator:'abe8c4b670421eeffe8c6908ead9c9392aa719103837a613375a03a7c9b57b40'},
  {...services,validator:'56fba53121a27eee7b06547eec557eed9f53dd1f2276d84d7fc40fea3ae0d58b',compact:true},
  {...services,validator:'666397942f154723eebfc4e34d0599e8d65989fd9bcc67e31515a6a822af6496',compact:true,strokes:32768},
];

export function validatorStrokes(hash) {
  return implementations.find(entry=>entry.validator===hash)?.strokes;
}

export function compactScan(hash) {
  return implementations.some(entry=>entry.validator===hash && entry.compact);
}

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
