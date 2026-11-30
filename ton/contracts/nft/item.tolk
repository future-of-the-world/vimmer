import "messages"

fun onInternalMessage(in: InMessage) {
    var data = ItemData.fromCell(contract.getData());
    val op = in.body.preloadUint(32);
    if (op == 0x494e4954) {
        assert (in.senderAddress == data.collection) throw 413;
        Initialize.fromSlice(in.body);
        createMessage({dest: data.collection, value: grams("0.01"), bounce: BounceMode.NoBounce,
            body: Ack {id: data.id}}).send(SEND_MODE_PAY_FEES_SEPARATELY);
        return;
    }
    if (op == 0x2fcb26a2) {
        val request = GetStaticData.fromSlice(in.body);
        createMessage({dest: in.senderAddress, value: 0, bounce: BounceMode.NoBounce,
            body: ReportStaticData {queryId: request.queryId, index: data.id, collection: data.collection}})
            .send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE);
        return;
    }
    assert (op == 0x5fcc3d14) throw 414;
    assert (in.senderAddress == data.owner) throw 413;
    val transfer = Transfer.fromSlice(in.body);
    var payload = transfer.forwardPayload;
    if (payload.loadBool()) {
        payload.loadRef();
        payload.assertEnd();
    }
    assert (in.valueCoins > transfer.forwardAmount) throw 412;
    // Spend only the incoming transfer budget. Do not ignore action errors:
    // if notification or change cannot be sent, ownership must not change.
    reserveGramsOnBalance(0, RESERVE_MODE_INCREASE_BY_ORIGINAL_BALANCE);
    if (transfer.forwardAmount > 0) {
        createMessage({dest: transfer.newOwner, value: transfer.forwardAmount, bounce: BounceMode.NoBounce,
            body: OwnershipAssigned {queryId: transfer.queryId, previousOwner: data.owner,
                forwardPayload: transfer.forwardPayload}}).send(SEND_MODE_PAY_FEES_SEPARATELY);
    }
    if (transfer.responseDestination != null) {
        createMessage({dest: transfer.responseDestination!, value: 0, bounce: BounceMode.NoBounce,
            body: Excesses {queryId: transfer.queryId}}).send(SEND_MODE_CARRY_ALL_BALANCE);
    }
    data.owner = transfer.newOwner;
    contract.setData(data.toCell());
}

get fun get_handle(): cell {
    return ItemData.fromCell(contract.getData()).handle;
}

get fun get_nft_data(): (int, int, address, address, cell) {
    val d = ItemData.fromCell(contract.getData());
    return (-1, d.id, d.collection, d.owner, d.art);
}
