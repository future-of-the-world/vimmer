import { Address } from '@ton/core';
import {
  acceptsService,
  bindsTemplate,
  checkPeer,
  compactScan,
  supportsGeometryMint,
  supportsReceipts,
  validatorStrokes,
} from './contract-releases.mjs';

export function approvedPolicy(config, data) {
  const match = config.mintPolicies?.find(
    p =>
      ['controller', 'pricing', 'validator'].every(role => Address.parse(p[role]).equals(Address.parse(data[role]))) &&
      ['route', 'revision', 'mintFeeNano', 'years'].every(key => p[key] === data[key]),
  );
  if (!match) throw Error('Unauthorized mint route or pricing');
  return match;
}

// The API can select a staged policy, never a new destination or amount.
export function verifiedMintTerms(config, data, observed, now = Math.floor(Date.now() / 1000)) {
  if (!Number.isSafeInteger(observed) || observed > now + 5 || now - observed >= 30)
    throw Error('Stale mint configuration');
  const policy = approvedPolicy(config, data);
  if (data.paused !== false || data.draining !== false || data.retired !== false) throw Error('Minting unavailable');
  const hash = role => {
    const { status, hash } = data.health[role];
    if (
      status !== 'active' ||
      !(role === 'collection' ? hash === config.collectionCodeHash : acceptsService(config, role, hash))
    )
      throw Error('Unapproved ' + role);
    return hash;
  };
  hash('collection');
  const controller = hash('controller'),
    pricing = hash('pricing'),
    validator = hash('validator');
  checkPeer(controller, 'pricing', pricing);
  checkPeer(controller, 'validator', validator);
  if (!supportsReceipts(controller, pricing) || !supportsGeometryMint(validator))
    throw Error('Unsupported mint implementation');
  // Pricing rounds a full basechain cell up once per year, then multiplies by term.
  const rate = 1023n * BigInt(data.rate.bit) + BigInt(data.rate.cell);
  const unit = ((rate * 31536000n + 65535n) / 65536n) * BigInt(policy.years);
  if (unit <= 0n || unit > BigInt(policy.maxUnitNano)) throw Error('Storage unit outside approved policy');
  return {
    controller: Address.parse(policy.controller),
    pricing: Address.parse(policy.pricing),
    route: BigInt(policy.route),
    revision: BigInt(policy.revision),
    mintFee: BigInt(policy.mintFeeNano),
    unit,
    codeCells: BigInt(config.itemCells),
    geometryMint: true,
    receipts: true,
    mintPaused: false,
    template: bindsTemplate(controller) ? BigInt('0x' + config.mintCode.item) : undefined,
    strokes: validatorStrokes(validator),
    compact: compactScan(validator),
  };
}
