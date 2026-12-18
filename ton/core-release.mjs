// Only releases reviewed against this Collection and the current service
// interfaces belong here. A Git revision alone is not a code trust anchor.
export const previous = Object.freeze({
  commit:'50ed9947bd4b36b5eb03a83a31b1c18e182cb099',
  collection:'8debc62dcd0a4c1ca98ecb7ccff3559cfbce48fbc7f773f7b3627090a9786bfe',
  controller:'a9b8f2fdbc238a268b3e6ca18817288f64091be7fb782793c878b10ba4f08c8e',
  validator:'ffb4b8c0e7a2af5e1345bb64e5e199d12b3ff997f1afc155c0bc861f6ecb6337',
  pricing:'9b1fa960522eaa021a86ad818cd797aba8b4e4cff9580a461b7669e56bf6d3a0',
});

export function acceptsService(config,role,hash) {
  if (hash===config[role+'CodeHash']) return true;
  return config.network==='testnet' && config.collectionCodeHash===previous.collection &&
    config.rollbackCommit===previous.commit && hash===previous[role];
}
