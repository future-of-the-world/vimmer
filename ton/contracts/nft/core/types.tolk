import "@stdlib/exotic-cells"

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
struct (0x5345414c) Seal { issuance: uint64; id: uint256 }
struct (0x53454144) Sealed { issuance: uint64; id: uint256 }
struct (0x41425254) Abort { issuance: uint64; id: uint256 }
struct (0x564f4944) Aborted { issuance: uint64; id: uint256 }

// A full 8192-byte page uses at most 65 canonical cells.
fun pageDigest(parts: array<slice>): uint256 asm "65 PUSHINT" "EXPLODEVAR" "HASHEXT_SHA256"
fun inspectPage(page: cell): (int, uint256) {
    var parts: array<slice> = [];
    var next = page;
    var size = 0;
    while (true) {
        var (s, exotic) = next.beginParseSpecial();
        val bits = s.remainingBitsCount();
        assert (!exotic && bits > 0 && bits % 8 == 0) throw 410;
        parts.push(s.loadBits(bits));
        size += bits / 8;
        assert (size <= 8192) throw 410;
        if (s.remainingRefsCount() == 0) { break; }
        assert (bits == 1016 && s.remainingRefsCount() == 1) throw 410;
        next = s.loadRef();
    }
    return (size, pageDigest(parts));
}
fun commitment(chunks: map<uint16, cell>): uint256 {
    return beginCell().storeDict(chunks.toLowLevelDict()).endCell().hash();
}
