export const mockOffersKey = 'vimmers-mock-offers-v1';

export function readMockOffers() {
  const offers = JSON.parse(localStorage.getItem(mockOffersKey) ?? '[]');
  // Read older offers without rewriting storage until the next successful change.
  return offers.map(offer => offer.status === 'pending' ? { ...offer, status: 'active' } : offer);
}

function write(offers) {
  localStorage.setItem(mockOffersKey, JSON.stringify(offers));
  return offers;
}

// An unfinished decimal (including a bare separator) is fine while editing.
export const isOfferAmountDraft = value => /^[0-9]*(?:[.,][0-9]{0,9})?$/.test(value);

export function normalizeOfferAmount(value) {
  const amount = value.trim();
  if (!isOfferAmountDraft(amount) || !/[0-9]$/.test(amount) || !/[1-9]/.test(amount)) {
    throw new Error('Enter a positive amount, with up to 9 decimal places.');
  }
  // Keep the amount as text so even the smallest TON fraction is exact.
  const [whole, fraction] = amount.split(/[.,]/);
  const integer = whole.replace(/^0+(?=[0-9])/, '') || '0';
  return fraction ? `${integer}.${fraction}` : integer;
}

export function sendMockOffer(item, sender, value) {
  const amount = normalizeOfferAmount(value);
  if (!item.id || !item.ownerKey || !sender?.key || item.ownerKey === sender.key) {
    throw new Error('You can only send an offer for someone else’s drawing.');
  }
  const offers = readMockOffers();
  if (offers.some(offer => offer.itemId === item.id && offer.from === sender.key && offer.status === 'active')) {
    throw new Error('You already have an active offer for this drawing.');
  }
  return write([...offers, {
    id: crypto.randomUUID(), itemId: item.id, from: sender.key, sender: sender.address,
    to: item.ownerKey, amount, status: 'active',
  }]);
}

export function compareOfferAmounts(a, b) {
  const nano = amount => {
    const [whole, fraction = ''] = amount.split('.');
    return BigInt(whole + fraction.padEnd(9, '0'));
  };
  const difference = nano(b.amount) - nano(a.amount);
  return difference > 0n ? 1 : difference < 0n ? -1 : 0;
}

export function resolveMockOffer(id, key, status) {
  const offers = readMockOffers();
  const offer = offers.find(offer => offer.id === id);
  const allowed = status === 'withdrawn' ? offer?.from === key
    : status === 'accepted' && offer?.to === key;
  if (!key || !allowed || offer?.status !== 'active') {
    throw new Error('This offer is no longer available for that action.');
  }
  offer.status = status;
  if (status === 'withdrawn') offer.withdrawnAt = Date.now();
  return write(offers);
}
