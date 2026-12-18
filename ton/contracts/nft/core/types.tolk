// The initializer verifies the descriptor's commitment before installing
// the complete, immutable Item state.
struct Artwork {
    name: cell
    size: uint32
    commitment: uint256
}
struct Drawing {
    collection: address
    id: uint256
    issuance: uint64
    owner: address
    artwork: cell
    content: cell
}
struct (0x5345414c) Seal { issuance: uint64; id: uint256 }
struct (0x53454144) Sealed { issuance: uint64; id: uint256 }
