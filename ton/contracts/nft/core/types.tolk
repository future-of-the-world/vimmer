// The issuance binds the item address to the validator-approved content.
// The collection passes the descriptor and content through without decoding.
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
    content: cell?
}
struct (0x494e5354) Install { issuance:uint64; content:cell }
struct (0x5345414c) Seal { issuance: uint64; id: uint256 }
struct (0x53454144) Sealed { issuance: uint64; id: uint256 }
