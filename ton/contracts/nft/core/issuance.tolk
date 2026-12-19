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
// The wallet commits to the template, independently of the Validator's
// drawing checks. The extra reference leaves the bounce header unchanged.
struct Template { hash:uint256 }
struct BoundIssue { issue:Issue; template:Cell<Template> }

// A drain permit binds the original submission, owner and storage rate.
// The Validator still produces the derived name key and physical cell count.
struct Permit { owner:address; unit:coins; draft:cell }
struct (0x47524345) Handover {
    epoch:uint64
    from:address
    to:address
    deadline:uint32
    permits:map<uint64,uint256>
}
// Keep request, ID and owner in the bounce root. Older issuers receive
// just Pages; a reporting issuer also receives authenticated storage facts.
struct (0x49534654) ReportIssue {
    request:uint64
    id:uint256
    owner:address
    template:uint256?
    issue:Cell<Issue>
}
struct Pages { drawings:address; names:address }
struct Registration { destinations:Pages; owner:address?; facts:cell }
struct (0x444f4e49) Issued { request: uint64; id: uint256; pages:cell? }
// The return address is always the authenticated sender, never a body field.
struct (0x5245434e) Reconcile { request:uint64; id:uint256; due:uint32 }
struct (0x50554c53) Pulse { epoch:uint64 }
struct (0x4d4f5245) More { epoch:uint64 }
struct (0x52534d45) Resume { id: uint256 }
struct (0x4354524c) Authorize { controller: address }
struct (0x55524c21) Preview { prefix: cell; extension: cell }
