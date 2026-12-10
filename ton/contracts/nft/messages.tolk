struct (0x4d4e5432) Mint { revision: uint64; handle: cell; art: cell }
struct (0x43464732) SetConfig { mintFee: coins; placementFee: coins; saleBps: uint16; treasury: address; mintPaused: bool; offersPaused: bool }
struct (0x544d5032) SetItemTemplate { code: cell }
struct (0x56414c32) SetValidator { validator: address }
struct (0x41444d2b) NominateAdmin { successor: address }
struct (0x41444d21) AcceptAdmin {}
struct (0x52545232) RetryAck { id: uint256 }
struct (0x494e4932) Initialize { id: uint256 }
struct (0x41434b21) Ack { id: uint256 }

struct (0x4f464632) PlaceOffer { id: uint256; nonce: uint64; epoch: uint64; revision: uint64; price: coins }
struct (0x46574432) FundOffer { nonce: uint64; epoch: uint64; buyer: address; treasury: address; price: coins; fee: coins; saleBps: uint16 }
struct (0x41434332) AcceptOffer { key: uint256 }
struct (0x43414e32) CancelOffer { key: uint256 }

struct (0x5fcc3d14) Transfer {
    queryId: uint64
    newOwner: address
    responseDestination: address?
    customPayload: cell?
    forwardAmount: coins
    forwardPayload: RemainingBitsAndRefs
}
struct (0x05138d91) OwnershipAssigned { queryId: uint64; previousOwner: address; forwardPayload: RemainingBitsAndRefs }
struct (0xd53276db) Excesses { queryId: uint64 }
struct (0x2fcb26a2) GetStaticData { queryId: uint64 }
struct (0x8b771735) ReportStaticData { queryId: uint64; index: uint256; collection: address }

struct ItemData {
    id: uint256
    collection: address
    owner: address
    active: bool
    epoch: uint64
    escrow: coins
    handle: cell
    art: cell
    offers: map<uint256, Cell<Offer>>
    lastSale: Cell<Sale>?
}
struct Sale { key: uint256 }
struct Offer { buyer: address; treasury: address; price: coins; saleBps: uint16; epoch: uint64 }

const OFFER_ALLOWANCE = grams("0.12")
const OFFER_STORAGE = grams("0.02")
const ACTION_ALLOWANCE = grams("0.05")
const ITEM_STORAGE = grams("0.05")
const MINT_ALLOWANCE = grams("0.20")

fun pay(dest: address, value: coins, mode: int = 0) {
    if (value > 0) {
        createMessage({dest, value, bounce:BounceMode.NoBounce, body:createEmptyCell()})
            .send(SEND_MODE_PAY_FEES_SEPARATELY | mode);
    }
}
fun change(dest: address, mode: int = 0) {
    createMessage({dest, value:0, bounce:BounceMode.NoBounce, body:createEmptyCell()})
        .send(SEND_MODE_CARRY_ALL_BALANCE | mode);
}
fun returnMessageFunds(dest: address) {
    createMessage({dest, value:0, bounce:BounceMode.NoBounce, body:createEmptyCell()})
        .send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE);
}
