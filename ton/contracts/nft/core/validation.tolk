// The controller authenticates the validator's decision and relays the
// approved issuance, without decoding names, data or storage descriptors.
struct (0x44454349) Decision { seq:uint64; payer:address; code:uint32; issue:cell? }
struct (0x53544745) Stage { controller:address; id:uint256; index:uint16; parts:cell }
struct (0x434c454e) Discard { key:uint256 }
struct (0x5343414e) ContinueScan { job:uint64 }
struct Draft { handle:cell; art:cell }
struct Submission { id:uint256; prefix:uint16; parts:cell }
