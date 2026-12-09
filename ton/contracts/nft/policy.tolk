// Policy IDs are immutable; 0 means minting is paused.
struct (0x504f4c2b) RegisterPolicy { version: uint32; validator: address }
struct (0x504f4c21) ActivatePolicy { version: uint32 }
struct (0x43484b21) Check { seq: uint64; payer: address; art: cell }
struct (0x444f4e45) Verdict { seq: uint64; payer: address; id: uint256; code: uint32 }
struct (0x45585021) Reclaim { seq: uint64 }
struct (0x52454a21) Rejected { code: uint32 }
