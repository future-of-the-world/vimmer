import assert from 'node:assert/strict';
import test from 'node:test';
import { isOfferAmountDraft, normalizeOfferAmount, resolveMockOffer } from '../../../web/vimmers/mock-offers.mjs';

test('offer editing allows unfinished decimals but rejects signs and extra separators', () => {
  for (const draft of ['', '0', '.', ',', '0.', '0,', '0.1', '0,001', '0.000000001']) {
    assert(isOfferAmountDraft(draft), draft);
  }
  for (const draft of ['-0.1', '+0.1', '1e3', '1,2.3', '1..3', ' 0.1', '0.0000000001']) {
    assert(!isOfferAmountDraft(draft), draft);
  }
});

test('submitted offers must be positive and normalize comma decimals without rounding', () => {
  for (const [value, expected] of [
    ['0.1', '0.1'], ['0,001', '0.001'], [',1', '0.1'], ['001.20', '1.20'],
    ['0,000000001', '0.000000001'], ['9007199254740993,123456789', '9007199254740993.123456789'],
  ]) {
    assert.equal(normalizeOfferAmount(value), expected);
  }
  for (const value of ['', '.', '1,', '0', '0,000', '-0.1', '1,2.3', '0.0000000001']) {
    assert.throws(() => normalizeOfferAmount(value), /Enter a positive amount/);
  }
});

test('only the recipient can accept and only the sender can withdraw', () => {
  const previous = Object.getOwnPropertyDescriptor(globalThis, 'localStorage');
  let saved = JSON.stringify(['a', 'b'].map(id => ({ id, from: 'sender', to: 'owner', status: 'pending' })));
  Object.defineProperty(globalThis, 'localStorage', {
    configurable: true,
    value: { getItem: () => saved, setItem: (key, value) => { saved = value; } },
  });
  try {
    assert.throws(() => resolveMockOffer('a', 'owner', 'declined'), /no longer available/);
    assert.throws(() => resolveMockOffer('a', 'sender', 'accepted'), /no longer available/);
    assert.throws(() => resolveMockOffer('a', 'owner', 'withdrawn'), /no longer available/);
    const [accepted] = resolveMockOffer('a', 'owner', 'accepted');
    assert.equal(accepted.status, 'accepted');
    assert.throws(() => resolveMockOffer('a', 'sender', 'withdrawn'), /no longer available/);
    const [, withdrawn] = resolveMockOffer('b', 'sender', 'withdrawn');
    assert.equal(withdrawn.status, 'withdrawn');
    assert(withdrawn.withdrawnAt > 0);
  } finally {
    if (previous) Object.defineProperty(globalThis, 'localStorage', previous);
    else delete globalThis.localStorage;
  }
});
