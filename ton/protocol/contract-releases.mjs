// Approval is by compiled code, not source revision or deployment order.
// The layout determines where to encode a new instance in StateInit.
export const collectionHash = '4f9d3fb0320403aeb71ca24f180104c08a822ccfdfc8d689cfbceeac11e5a091';
// The original permanent Collection has the same service and getter ABI.
export const originalCollectionHash = '486442bbe07e31491d5a922a0018eab7c952d6d6a31ae76ffa15e575a698bc6a';
const services = {
  controller: '9036da1e6f61b394ba3f7a165c466f710edb54b7aa870936d2dc9661efb9abcf',
  pricing: 'add45737676cad71f74b6e3300ae07174bac202056161eab6feff21ca28554d9',
  strokes: 8192,
  instanceField: true,
  recovery: true,
  receipts: true,
  bindsTemplate: true,
  settlement: true,
};
const initialValidator = '666397942f154723eebfc4e34d0599e8d65989fd9bcc67e31515a6a822af6496';
// Reports a truncated vector prefix as BAD_VMA instead of a cell underflow.
const guardedValidator = 'a7629b5a32e60d168bc595b6957574e5624777cb5eaebabca4f28dd1c671b27e';
const versionedValidator = '05de5a68210ac00f70cefe50d35a8cbf54c6224853761109196237474c54d392';
const geometryValidator = 'b77d3605b6f99c679a605237bc27e4d1d9147f037350eed50c988002e261c4cf';
export const collectionHashes = Object.freeze([originalCollectionHash, collectionHash]);
const implementations = [
  { ...services, validator: 'abe8c4b670421eeffe8c6908ead9c9392aa719103837a613375a03a7c9b57b40' },
  { ...services, validator: '56fba53121a27eee7b06547eec557eed9f53dd1f2276d84d7fc40fea3ae0d58b', compact: true },
  { ...services, validator: initialValidator, compact: true, strokes: 32768 },
  { ...services, validator: guardedValidator, compact: true, strokes: 32768 },
  { ...services, validator: versionedValidator, compact: true, strokes: 32768, vmaVersion: 1 },
  { ...services, validator: geometryValidator, compact: true, strokes: 32768, vmaVersion: 1, geometryId: true },
];

// Fresh deployments and Validator upgrades embed this release. Keep prior
// code recognizable for monitoring, independently of mint eligibility.
export const deploymentHashes = Object.freeze({
  collection: collectionHash,
  controller: services.controller,
  pricing: services.pricing,
  validator: geometryValidator,
  initializer: '50631487075195b45872992fcd8c2145f0536c18e8dd1d662b6232cc08634dbd',
  page: '4b002d1126f413a31bc3fb1431d5ecd56c61d586002762577e9dace7a3374ea9',
  item: 'c8726e7877797eddd5a51843538915c17ae4bea32d6a396439fc3f2c37aa8cd3',
});

// Upgrading an existing registry also requires its previous Validator to
// use the permanent ID. Future formats can share it without sharing VMA 1.
export const geometryValidators = Object.freeze(
  implementations.filter(entry => entry.geometryId).map(entry => entry.validator),
);

// The first versioned Validator still used byte IDs. Recognition for
// monitoring does not make a release eligible for geometry mints.
export function supportsGeometryMint(hash) {
  return implementations.some(entry => entry.validator === hash && entry.vmaVersion === 1 && entry.geometryId);
}

export function validatorStrokes(hash) {
  return implementations.find(entry => entry.validator === hash)?.strokes;
}

export function compactScan(hash) {
  return implementations.some(entry => entry.validator === hash && entry.compact);
}

export function bindsTemplate(controller) {
  return implementations.some(entry => entry.bindsTemplate && entry.controller === controller);
}

// Generated from the same approvals used by deployment and monitoring.
export const serviceHashes = Object.fromEntries(
  ['collection', 'controller', 'pricing', 'validator'].map(role => [
    role,
    role === 'collection' ? collectionHashes : [...new Set(implementations.map(entry => entry[role]))],
  ]),
);

export function approvedService(role, hash) {
  return serviceHashes[role]?.includes(hash) ?? false;
}

// Independent rotations need not share an instance or release. Do not
// silently remove a Controller's receipt or worker recovery capability.
export function checkPeer(controller, role, hash) {
  const issuer = implementations.find(entry => entry.controller === controller);
  const feature = role === 'pricing' ? 'receipts' : 'recovery';
  if (
    !issuer ||
    !implementations.some(
      entry => entry[role] === hash && entry.settlement === issuer.settlement && (!issuer[feature] || entry[feature]),
    )
  ) {
    throw Error('Incompatible ' + role + ' implementation');
  }
}

export function supportsReceipts(controller, pricing) {
  return implementations.some(entry => entry.receipts && entry.controller === controller && entry.pricing === pricing);
}

export function serviceLayout(collection, hashes) {
  const match = implementations.find(
    entry =>
      collectionHashes.includes(collection) &&
      ['controller', 'pricing', 'validator'].every(role => entry[role] === hashes[role]),
  );
  if (!match) throw Error('Unapproved service implementation');
  return { instanceField: match.instanceField, recovery: !!match.recovery, settlement: !!match.settlement };
}

export function acceptsService(config, role, hash) {
  const expected = config[role + 'CodeHash'];
  if (config.network !== 'testnet') return hash === expected;
  return (
    collectionHashes.includes(config.collectionCodeHash) &&
    approvedService(role, expected) &&
    approvedService(role, hash)
  );
}
