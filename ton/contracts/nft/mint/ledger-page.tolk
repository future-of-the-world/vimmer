import "claims"
import "registry"

// An entire frozen account must fit in one signed wallet message.
// A 512-entry page with every child pinned leaves room for code, cell
// indexing and the wallet envelope within TON's 65,535-byte limit.
const CLAIM_CAPACITY = 512

// Only a parent may append. No administrative mutation, delete, or code
// replacement. A full page always answers its own keys before descending.
fun onInternalMessage(in: InMessage) {
    if (in.body.isEmpty()) {
        return;
    }
    var p = LedgerPage.fromCell(contract.getData());
    val op = in.body.preloadUint(32);
    if (in.senderAddress != p.parent) {
        if (op == 0x50414745) {
            val a = Opened.fromSlice(in.body);
            val q = a.query.load();
            verifyChild(contract.getCode(), p.depth, q.key, in.senderAddress);
            assert (a.generation != 0 && p.count == CLAIM_CAPACITY) throw 417;
            val n = digit(q.key, p.depth);
            val g = p.births.get(n);
            if (g.isFound) {
                assert (g.loadValue() == a.generation) throw 417;
            } else {
                p.births.set(n, a.generation);
                contract.setData(p.toCell());
            }
            accessChild(contract.getCode(), p.depth, a.generation, q);
            return;
        }
        val a = ClaimResult.fromSlice(in.body);
        val key = a.query.load().key;
        verifyChild(contract.getCode(), p.depth, key, in.senderAddress);
        assert (p.births.exists(digit(key, p.depth))) throw 417;
        createMessage({ dest: p.parent, value: 0, bounce: BounceMode.NoBounce, body: a }).send(
            SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE,
        );
        return;
    }
    if (op == 0x4f50454e) {
        val q = Open.fromSlice(in.body);
        assert (digit(q.query.load().key, p.depth - 4) == p.digit) throw 413;
        if (p.generation == 0) {
            p.generation = blockchain.logicalTime();
            contract.setData(p.toCell());
        }
        createMessage({ dest: p.parent, value: 0, bounce: BounceMode.NoBounce, body: Opened {
                query: q.query,
                generation: p.generation,
            } }).send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE);
        return;
    }
    val q = AccessClaim.fromSlice(in.body);
    assert (p.generation != 0 && p.generation == q.generation) throw 417;
    assert (digit(q.key, p.depth - 4) == p.digit) throw 413;
    val old = p.entries.get(q.key);
    var result: Cell<Claim>? = null;
    if (old.isFound) {
        result = old.loadValue().toCell();
    } else if (p.count == CLAIM_CAPACITY) {
        val g = p.births.get(digit(q.key, p.depth));
        if (g.isFound || q.counterpart != null) {
            accessChild(contract.getCode(), p.depth, g.isFound ? g.loadValue() : 0, q);
            return;
        }
    } else if (q.counterpart != null) {
        val base = contract.getOriginalBalance() - in.valueCoins;
        p.count += 1;
        val record = Claim {
            counterpart: q.counterpart!,
            request: q.request,
            reading: Reading {
                ordinal: p.count,
                micrograms: min((max(0, base) + 999) / 1000, (1 << 41) - 1),
            },
        };
        assert (p.entries.addIfNotExists(q.key, record)) throw 417;
        result = record.toCell();
        contract.setData(p.toCell());
    }
    createMessage({ dest: p.parent, value: 0, bounce: BounceMode.NoBounce, body: ClaimResult {
            query: q.toCell(),
            page: contract.getAddress(),
            record: result,
        } }).send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE);
}

get fun locate(key: uint256, expected: uint64): (cell?, address?, uint64) {
    val p = LedgerPage.fromCell(contract.getData());
    assert (
        expected != 0 && p.generation == expected && digit(key, p.depth - 4) == p.digit
    ) throw 417;
    val e = p.entries.get(key);
    if (e.isFound) {
        return (e.loadValue().toCell(), null, 0);
    }
    if (p.births.isEmpty()) {
        return (null, null, 0);
    }
    val n = digit(key, p.depth);
    val childGeneration = p.births.get(n);
    if (!childGeneration.isFound) {
        return (null, null, 0);
    }
    return (
        null,
        child(contract.getCode(), n, p.depth).calculateAddress(),
        childGeneration.loadValue(),
    );
}

get fun get_storage(): (int, address, int, int, int) {
    val p = LedgerPage.fromCell(contract.getData());
    return (1, p.parent, p.generation, p.depth, p.count);
}
