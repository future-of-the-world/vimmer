// Append-only pages. Once full, a page still answers lookups, but new
// entries descend four more hash bits. No record needs to move.
const FIRST_BITS = 10
// At most 1024 distinct keys can share a terminal prefix, so the
// last page cannot overflow even if several issuances race.
const LAST_BITS = 246
const PAGE_SIZE = 16000
const CHECK_DRAWING = 0
const CHECK_NAME = 1
const INSTALLING = 2
const SAVE_NAME = 3
const SAVE_DRAWING = 4
const REPLAY = 5
const RECONCILE = 6
// TON stamps each internal message with its sending transaction's time.
// Bound both hops so absence can be proven without permanent tombstones.
const DELIVERY_WINDOW = 7200
struct (0x4e534541) Uninstalled {
    issuance:uint64
    id:uint256
    observed:uint32
    expiredOwner:address?
}

struct Cursor {
    id:uint256
    issuance:uint64
    step:uint8
    width:uint8
    requester:address? = null
}
// Preserve the ordinal and pre-grant balance on the actual write, not
// on a later retry. Two inline readings plus a receipt still fit a leaf
// (643 + 1 + 2*55 bits plus a 267-bit label even for a single key).
struct Reading { ordinal:uint14; micrograms:uint41 }
struct RegistryFacts {
    collectionBalance:coins
    fixedCells:uint16
    drawing:Reading
    name:Reading
}
struct Receipt {
    reported:bool
    nameReading:Reading
    controller:address
    request:uint64
    issuance:uint64
    namePath:uint248
}
struct (0x50414745) Access {
    cursor:Cursor
    key:uint256
    initialize:bool
    value:cell?
}
struct (0x50414744) Result {
    cursor:Cursor
    reading:Cell<Reading>?
    key:uint256
    full:bool
    value:cell?
}
struct Page {
    collection:address
    path:uint248
    count:uint16
    entries:map<uint256,slice>
}
fun byName(step:int):bool {
    return step == CHECK_NAME || step == SAVE_NAME;
}
fun pathFor(key:uint256,name:bool,width:int):uint248 {
    assert (width >= FIRST_BITS && width <= LAST_BITS && (width-FIRST_BITS)%4 == 0) throw 416;
    // A leading one preserves prefix length; the next bit separates namespaces.
    return (((name ? 3 : 2) << width) | (key >> (256-width))) as uint248;
}

struct Identity { collection:address; id:uint256 }
struct (0x494e5354) Activate {
    issuance:uint64
    id:uint256
    owner:address
    funding:coins
    template:cell
    artwork:cell
    content:cell
}
