import "registry"

// Version 1: a full 256-bit key names exactly one counterpart. The issuing
// request and the first rent reading make settlement replayable without
// storing a registrar address, payment policy, or any provisional record.
struct Claim {
    counterpart: uint256
    request: uint64
    reading: Reading
}

// Null counterpart is a read. Context belongs to the caller: it never
// enters persistent storage. An append returns the incumbent on conflict.
struct (0x4c475231) AccessClaim {
    key: uint256
    counterpart: uint256?
    request: uint64
    generation: uint64 = 0
    context: cell
}

struct (0x4c475341) ClaimResult {
    query: Cell<AccessClaim>
    page: address
    record: Cell<Claim>?
}

struct (0x4f50454e) Open {
    query: Cell<AccessClaim>
}

struct (0x50414745) Opened {
    query: Cell<AccessClaim>
    generation: uint64
}

struct LedgerPage {
    generation: uint64
    births: map<uint8, uint64>
    parent: address
    digit: uint8
    depth: uint9
    count: uint14
    entries: map<uint256, Claim>
}

fun digit(key: uint256, depth: int): uint8 {
    assert (depth <= 252) throw 412;
    return ((key >> (252 - depth)) & 15) as uint8;
}

fun child(code: cell, n: uint8, depth: int): AutoDeployAddress {
    return {
        stateInit: {
            code,
            data: LedgerPage {
                generation: 0,
                births: [],
                parent: contract.getAddress(),
                digit: n,
                depth: (depth + 4) as uint9,
                count: 0,
                entries: [],
            }.toCell(),
        },
    };
}

// A child must announce its birth before its parent authorizes any writes.
// An empty redeployment at a previously used address cannot start over.
fun accessChild(code: cell, depth: int, generation: uint64, q: AccessClaim) {
    val dest = child(code, digit(q.key, depth), depth);
    if (generation == 0) {
        assert (q.counterpart != null) throw 417;
        createMessage({ dest, value: 0, bounce: BounceMode.Only256BitsOfBody, body: Open {
                query: q.toCell(),
            } }).send(
            SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE | SEND_MODE_BOUNCE_ON_ACTION_FAIL,
        );
    } else {
        q.generation = generation;
        createMessage({ dest: dest.calculateAddress(), value: 0, bounce: BounceMode.Only256BitsOfBody, body: q }).send(
            SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE,
        );
    }
}

fun verifyChild(code: cell, depth: int, key: uint256, sender: address) {
    assert (sender == child(code, digit(key, depth), depth).calculateAddress()) throw 413;
}
