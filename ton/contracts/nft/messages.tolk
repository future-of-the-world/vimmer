// Local sandbox protocol. Registry status: 0 = absent, 1 = pending, 2 = minted.
struct (0x4e4d4e54) Mint { version: uint32; nameVersion: uint32; price: coins; handle: cell; art: cell }
struct (0x50524345) SetPrice { price: coins }
struct (0x41444d2b) NominateAdmin { successor: address }
struct (0x5452532b) NominateTreasury { successor: address }
struct (0x41444d21) AcceptAdmin {}
struct (0x54525321) AcceptTreasury {}
struct (0x52545259) Retry { id: uint256; art: cell }
struct (0x57495448) WithdrawRevenue { amount: coins }
struct (0x494e4954) Initialize {}
struct (0x41434b21) Ack { id: uint256 }
// TEP-62 transfer messages. The final slice includes the Either discriminator.
struct (0x5fcc3d14) Transfer {
    queryId: uint64
    newOwner: address
    responseDestination: address?
    customPayload: cell?
    forwardAmount: coins
    forwardPayload: RemainingBitsAndRefs
}
struct (0x05138d91) OwnershipAssigned {
    queryId: uint64
    previousOwner: address
    forwardPayload: RemainingBitsAndRefs
}
struct (0xd53276db) Excesses { queryId: uint64 }

struct (0x2fcb26a2) GetStaticData { queryId: uint64 }
struct (0x8b771735) ReportStaticData { queryId: uint64; index: uint256; collection: address }

struct ItemData { id: uint256; collection: address; owner: address; art: cell; handle: cell }
