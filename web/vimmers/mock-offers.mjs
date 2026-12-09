export const mockOffersKey = 'vimmers-mock-offers-v1';

export function readMockOffers() {
  return JSON.parse(localStorage.getItem(mockOffersKey) ?? '[]');
}

function write(offers) {
  localStorage.setItem(mockOffersKey, JSON.stringify(offers));
  return offers;
}

export function sendMockOffer(item, sender, value) {
  const amount = value.trim();
  if (!/^(?:0|[1-9]\d{0,8})(?:\.\d{1,9})?$/.test(amount) || !/[1-9]/.test(amount)) {
    throw new Error('Enter a positive amount, with up to 9 decimal places.');
  }
  if (!item.id || !item.ownerKey || !sender?.key || item.ownerKey === sender.key) {
    throw new Error('You can only send an offer for someone else’s drawing.');
  }
  const offers = readMockOffers();
  if (offers.some(offer => offer.itemId === item.id && offer.from === sender.key && offer.status === 'pending')) {
    throw new Error('You already have a pending offer for this drawing.');
  }
  return write([...offers, {
    id: crypto.randomUUID(), itemId: item.id, from: sender.key, sender: sender.address,
    to: item.ownerKey, amount, status: 'pending',
  }]);
}

export function resolveMockOffer(id, key, status) {
  const offers = readMockOffers();
  const offer = offers.find(offer => offer.id === id);
  const allowed = status === 'withdrawn' ? offer?.from === key
    : ['accepted', 'declined'].includes(status) && offer?.to === key;
  if (!key || !allowed || offer?.status !== 'pending') {
    throw new Error('This offer is no longer available for that action.');
  }
  offer.status = status;
  return write(offers);
}
