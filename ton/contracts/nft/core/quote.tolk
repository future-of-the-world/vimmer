struct (0x50524943) Priced {
    payer:address
    treasury:address
    price:coins
    route:uint64
    expires:uint32
    submission:cell
}
struct (0x51554f54) AcceptQuote {
    controller:address
    route:uint64
    revision:uint64
    submission:cell
}
