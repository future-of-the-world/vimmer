// All amounts are part of the advertised price, never surcharges.
struct Funding {
    collection:coins
    controller:coins
    validator:coins
    workers:coins
    pricing:coins
    drawings:coins
    names:coins
    years:uint16
}
fun Funding.total(self):int {
    return self.collection + self.controller + self.validator + self.workers + self.pricing + self.drawings + self.names;
}
struct (0x50524943) Priced {
    payer:address
    treasury:address
    price:coins
    route:uint64
    expires:uint32
    unit:coins
    funding:Cell<Funding>
    submission:cell
}
// Optional correlation on the existing wallet payment. Keep the token
// and payer in the root so a bounced handoff can return a tagged result.
struct (0x514d494e) MintQuote {
    token:uint128
    controller:address
    route:uint64
    revision:uint64
    submission:cell
}
struct (0x504d494e) MintPrice { token:uint128; payer:address; terms:Cell<Priced> }
struct (0x4d464149) Declined { token:uint128 }
struct (0x4d444f4e) Minted { token:uint128; id:uint256 }
struct (0x51554f54) AcceptQuote {
    controller:address
    route:uint64
    revision:uint64
    submission:cell
}
