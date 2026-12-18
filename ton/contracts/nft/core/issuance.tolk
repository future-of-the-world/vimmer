import "types"

// A request number belongs to one controller. The collection assigns its own
// non-reusable issuance number before it sends anything to the item.
struct (0x49535355) Issue {
    request: uint64
    id: uint256
    owner: address
    key: uint256
    funding: coins
    artwork: Cell<Artwork>
    first: cell
    complete: bool
}
struct (0x444f4e49) Issued { request: uint64; id: uint256; success: bool }
struct (0x52534d45) Resume { id: uint256 }
struct (0x4354524c) Authorize { controller: address }
struct (0x55524c21) Preview { prefix: cell; extension: cell }
