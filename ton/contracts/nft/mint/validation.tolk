// The controller authenticates the validator's decision and relays the
// approved issuance, without decoding names, data or storage descriptors.
struct (0x44454349) Decision { seq:uint64; payer:address; code:uint32; issue:cell?; balances:Cell<Balances>? = null }
struct Balances { primary:coins; workers:coins; due:bool }
struct (0x5343414e) ContinueScan { job:uint64; round:uint32; payer:address }
struct (0x45585052) ExpireScan { job:uint64 }
struct (0x504f4f4c) FundWorkers {}
struct (0x53574550) SweepWorkers { payer:address }
struct Draft { handle:cell; art:cell }
struct BoundDraft { template:uint256; draft:Draft }
struct Submission { id:uint256; content:cell }
