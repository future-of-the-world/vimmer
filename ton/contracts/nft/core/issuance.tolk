// A request number belongs to one controller. The collection assigns its own
// non-reusable issuance number before it sends anything to the item.
struct (0x49535355) Issue {
    request: uint64
    id: uint256
    owner: address
    key: uint256
    // Validator reports the physical data footprint; only the Controller
    // supplies the rate from the payer's pinned Pricing quote.
    dataCells: uint16
    unit: coins
    artwork: cell
    content: cell
}
struct Pages { drawings:address; names:address }
struct (0x444f4e49) Issued { request: uint64; id: uint256; pages:Cell<Pages>? }
struct (0x52534d45) Resume { id: uint256 }
struct (0x4354524c) Authorize { controller: address }
struct (0x55524c21) Preview { prefix: cell; extension: cell }
