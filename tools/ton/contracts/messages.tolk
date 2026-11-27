// Local sandbox protocol. Registry status: 0 = absent, 1 = pending, 2 = minted.
struct (0x4d494e54) Mint { art: cell }
struct (0x52545259) Retry { art: cell }
struct (0x494e4954) Initialize {}
struct (0x41434b21) Ack { id: uint256 }
struct ItemData { id: uint256; collection: address; owner: address; art: cell }
