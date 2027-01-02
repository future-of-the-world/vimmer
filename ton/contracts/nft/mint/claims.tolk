// Records never move. A full prefix can have sixteen children. The
// parent remembers each child’s birth LT before its first write. An
// empty redeployment at the same address cannot answer later queries.
import "registry"

const QUERY = 1
const SAVE = 2
const RESERVE = 3
const RELEASE = 4
const RETRY = 5

struct Grant {
    page: address
    reading: Reading
}

struct Lock {
    id: uint256
    request: uint64
    reading: Reading
}

struct Saved {
    request: uint64
    key: uint256
    drawing: Reading
    name: Grant
}

struct (0x434c414d) Ask {
    id: uint256
    key: uint256
    request: uint64
    until: uint32
    action: uint8
    generation: uint64 = 0
    grant: Cell<Grant>? = null
}

struct (0x43414e53) Ack {
    query: Cell<Ask>
    page: address
    value: cell?
}

struct (0x4f50454e) Open {
    query: Cell<Ask>
}

struct (0x50414745) Opened {
    query: Cell<Ask>
    generation: uint64
}

struct LedgerPage {
    generation: uint64
    births: map<uint8, uint64>
    parent: address
    digit: uint8
    depth: uint9
    count: uint14
    seen: uint16
    entries: map<uint256, slice>
}

fun nameOp(q: Ask): bool {
    return q.action == RESERVE || q.action == RELEASE;
}

fun path(q: Ask): uint256 {
    return nameOp(q) ? q.key : q.id;
}

fun funds(base: int, count: int): Reading {
    return Reading {
        ordinal: count as uint14,
        micrograms: min((max(0, base) + 999) / 1000, (1 << 41) - 1),
    };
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
                seen: 0,
                entries: [],
            }.toCell(),
        },
    };
}

fun forward(code: cell, depth: int, births: map<uint8, uint64>, q: Ask) {
    val n = digit(path(q), depth);
    val dest = child(code, n, depth);
    val g = births.get(n);
    if (!g.isFound) {
        assert (q.action == SAVE || q.action == RESERVE) throw 417;
        createMessage({ dest, value: 0, bounce: BounceMode.Only256BitsOfBody, body: Open {
                query: q.toCell(),
            } }).send(
            SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE | SEND_MODE_BOUNCE_ON_ACTION_FAIL,
        );
    } else {
        q.generation = g.loadValue();
        createMessage({ dest: dest.calculateAddress(), value: 0, bounce: BounceMode.Only256BitsOfBody, body: q }).send(
            SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE,
        );
    }
}

fun opened(
    code: cell,
    depth: int,
    mutate seen: uint16,
    mutate births: map<uint8, uint64>,
    a: Opened,
    sender: address,
) {
    val q = a.query.load();
    val n = digit(path(q), depth);
    assert (a.generation != 0 && sender == child(code, n, depth).calculateAddress()) throw 413;
    val known = births.get(n);
    if (known.isFound) {
        assert (known.loadValue() == a.generation) throw 417;
    } else {
        births.set(n, a.generation);
        seen |= 1 << n;
    }
    forward(code, depth, births, q);
}

fun verify(code: cell, depth: int, seen: uint16, q: Ask, sender: address) {
    val n = digit(path(q), depth);
    assert ((seen & (1 << n)) != 0 && sender == child(code, n, depth).calculateAddress()) throw 413;
}

fun answer(dest: address, q: Ask, value: cell?) {
    createMessage({ dest, value: 0, bounce: BounceMode.NoBounce, body: Ack {
            query: q.toCell(),
            page: contract.getAddress(),
            value,
        } }).send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE);
}

fun write(mutate entries: map<uint256, slice>, mutate count: uint14, q: Ask, base: int): cell? {
    val key = path(q);
    val old = entries.get(key);
    if (old.isFound) {
        if (!nameOp(q)) {
            return beginCell().storeSlice(old.loadValue()).endCell();
        }
        val l = Lock.fromSlice(old.loadValue());
        if (l.id != q.id || l.request != q.request) {
            return null;
        }
        if (q.action == RELEASE) {
            assert (blockchain.now() >= q.until) throw 417;
            // Never reopen space above existing children: that would
            // allow an earlier name to be shadowed by its parent.
            entries.delete(key);
            if (count < PAGE_SIZE) {
                count -= 1;
            }
            return null;
        }
        return l.reading.toCell();
    }
    if (q.action == RESERVE && blockchain.now() < q.until - DELIVERY_WINDOW) {
        count += 1;
        val r = funds(base, count);
        entries.set(
            key,
            Lock {
                id: q.id,
                request: q.request,
                reading: r,
            }
            .toCell()
            .beginParse(),
        );
        return r.toCell();
    }
    if (q.action == SAVE) {
        count += 1;
        val s = Saved {
            request: q.request,
            key: q.key,
            drawing: funds(base, count),
            name: q.grant!.load(),
        };
        entries.set(key, s.toCell().beginParse());
        return s.toCell();
    }
    return null;
}

fun descend(entries: map<uint256, slice>, count: uint14, seen: uint16, depth: int, q: Ask): bool {
    if (count < PAGE_SIZE || entries.exists(path(q))) {
        return false;
    }
    if (q.action == SAVE || q.action == RESERVE) {
        return true;
    }
    return (seen & (1 << digit(path(q), depth))) != 0;
}
