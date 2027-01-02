import "claims"

fun onInternalMessage(in: InMessage) {
    if (in.body.isEmpty()) {
        return;
    }
    var p = LedgerPage.fromCell(contract.getData());
    val op = in.body.preloadUint(32);
    if (op == 0x50414745) {
        opened(
            contract.getCode(),
            p.depth,
            mutate p.seen,
            mutate p.births,
            Opened.fromSlice(in.body),
            in.senderAddress,
        );
        contract.setData(p.toCell());
        return;
    }
    if (in.senderAddress == p.parent) {
        if (op == 0x4f50454e) {
            val q = Open.fromSlice(in.body);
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
        val q = Ask.fromSlice(in.body);
        assert (p.generation != 0 && p.generation == q.generation) throw 417;
        if (descend(p.entries, p.count, p.seen, p.depth, q)) {
            forward(contract.getCode(), p.depth, p.births, q);
        } else {
            val v = write(
                mutate p.entries,
                mutate p.count,
                q,
                contract.getOriginalBalance() - in.valueCoins,
            );
            answer(p.parent, q, v);
        }
        contract.setData(p.toCell());
    } else {
        val a = Ack.fromSlice(in.body);
        verify(contract.getCode(), p.depth, p.seen, a.query.load(), in.senderAddress);
        createMessage({ dest: p.parent, value: 0, bounce: BounceMode.NoBounce, body: a }).send(
            SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE,
        );
    }
}

get fun locate(key: uint256): (cell?, address?) {
    val p = LedgerPage.fromCell(contract.getData());
    assert (p.generation > 0) throw 417;
    val e = p.entries.get(key);
    if (e.isFound) {
        return (beginCell().storeSlice(e.loadValue()).endCell(), null);
    }
    val n = digit(key, p.depth);
    if ((p.seen & (1 << n)) == 0) {
        return (null, null);
    }
    return (null, child(contract.getCode(), n, p.depth).calculateAddress());
}
