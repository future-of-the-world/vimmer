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
const specializedValidator = '693417205a089a0eed93d30f92176a44341e3ec67887fc840980a3d3113e2194';
export const collectionHashes = Object.freeze([originalCollectionHash, collectionHash]);
const routingController = '08f3a1f628b3fe557f20755a01b514cce4c00211911323af4b3f532906aa0b41';
const previousControllers = [
  { ...services, validator: 'abe8c4b670421eeffe8c6908ead9c9392aa719103837a613375a03a7c9b57b40' },
  { ...services, validator: '56fba53121a27eee7b06547eec557eed9f53dd1f2276d84d7fc40fea3ae0d58b', compact: true },
  { ...services, validator: initialValidator, compact: true, strokes: 32768 },
  { ...services, validator: guardedValidator, compact: true, strokes: 32768 },
  { ...services, validator: versionedValidator, compact: true, strokes: 32768, vmaVersion: 1 },
  { ...services, validator: geometryValidator, compact: true, strokes: 32768, vmaVersion: 1, geometryId: true },
  { ...services, validator: specializedValidator, compact: true, strokes: 32768, vmaVersion: 1, geometryId: true },
];

// Empty route extensions retain the existing Collection ABI. Do not
// approve byte-identity Validators for a new Controller.
const implementations = [
  ...previousControllers,
  ...previousControllers.filter(entry => entry.geometryId).map(entry => ({ ...entry, controller: routingController })),
];

// Fresh deployments and Validator upgrades embed this release. Keep prior
// code recognizable for monitoring, independently of mint eligibility.
export const deploymentHashes = Object.freeze({
  collection: collectionHash,
  controller: routingController,
  pricing: services.pricing,
  validator: specializedValidator,
  initializer: '50631487075195b45872992fcd8c2145f0536c18e8dd1d662b6232cc08634dbd',
  page: '4b002d1126f413a31bc3fb1431d5ecd56c61d586002762577e9dace7a3374ea9',
  item: 'c8726e7877797eddd5a51843538915c17ae4bea32d6a396439fc3f2c37aa8cd3',
});

// A directory has a different discovery and authorization ABI. These
// pins do not admit it through the legacy Collection verification path.
export const embeddedClaimHashes = Object.freeze({
  registrar: 'aa5b691b26db91f45ee4eedbf556729051b359dc0609097c2f5624a580bed373',
  'ledger-page': '494c3841106949175507d5116467d930411c1e2f6adbc2be127110e12cdcc468',
});
// The single-prefix implementation has a different state layout. Keep
// its pin for existing plans, never authorize a cross-layout code swap.
export const singlePrefixRegistrar = 'fae6617caf20e76a5f64e1ad5ea80f76ca17b6ad7b2bf8391fb0362a139fee1d';
export const directoryHashes = Object.freeze({
  directory: '44aa4fa39dbae92a03c4e8266e2af3a717846bf81423bbb436eb1744f3b2dfc7',
  registrar: '063ab38721d0045b93580d9e1c66f45ceae6d00c090bc9e7888795ec3a38d1e1',
  'ledger-page': '4d3e9520c68903b7609431fcf2421d7a6583a495538def4230ce6e3a1b6442ae',
  installer: '0b32dc7e5021293f9eda69da15bc0486238ccb3de534de4764450d190f8746e3',
  'registered-item': 'f0d3dd003ec7f404426bcaece3886517f3a81d2e01b483f76221f6a50ecac606',
  controller: routingController,
  pricing: services.pricing,
  validator: specializedValidator,
});

// Append replacement implementations only after verifying that pending jobs,
// reservations and the pinned root generation survive a same-address upgrade.
// The previous mixed layout is readable but not an in-place migration source.
export const claimRegistrarReleases = Object.freeze([directoryHashes.registrar]);

// Upgrading an existing registry also requires its previous Validator to
// use the permanent ID. Future formats can share it without sharing VMA 1.
export const geometryValidators = Object.freeze([
  ...new Set(implementations.filter(entry => entry.geometryId).map(entry => entry.validator)),
]);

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
  return (
    (role === 'collection' && hash === directoryHashes.directory) || (serviceHashes[role]?.includes(hash) ?? false)
  );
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
  if (config.directory) {
    return config.collectionCodeHash === directoryHashes.directory && hash === expected && approvedService(role, hash);
  }
  if (config.network !== 'testnet') return hash === expected;
  return (
    collectionHashes.includes(config.collectionCodeHash) &&
    approvedService(role, expected) &&
    approvedService(role, hash)
  );
}
