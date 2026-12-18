// Item address commits to the collection, content, original owner and issuance.
// The validator attests the byte hash; the page dictionary binds that verdict
// to the exact cells uploaded, independently of who pays to deliver them.
struct Artwork {
    name: cell
    size: uint32
    pages: uint16
    commitment: uint256
}
struct Drawing {
    collection: address
    id: uint256
    issuance: uint64
    owner: address
    active: bool
    artwork: Cell<Artwork>
    chunks: map<uint16, cell>
    count: uint16
    received: uint32
}
struct (0x50414745) Upload { issuance: uint64; index: uint16; chunk: cell }
struct (0x494e5354) Install { issuance:uint64; pages:cell }
struct (0x5345414c) Seal { issuance: uint64; id: uint256 }
struct (0x53454144) Sealed { issuance: uint64; id: uint256 }
struct (0x41425254) Abort { issuance: uint64; id: uint256 }
struct (0x564f4944) Aborted { issuance: uint64; id: uint256 }

fun commitment(chunks: map<uint16, cell>): uint256 {
    return beginCell().storeDict(chunks.toLowLevelDict()).endCell().hash();
}
