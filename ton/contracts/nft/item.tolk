import "messages"

fun onInternalMessage(in: InMessage) {
    if (in.body.isEmpty()) { return; }
    var data = ItemData.fromCell(contract.getData());
    val op = in.body.preloadUint(32);
    if (op == 0x494e4932 || op == 0x52545232) {
        assert (in.senderAddress == data.collection && in.valueCoins >= grams("0.02")) throw 413;
        val id = op == 0x494e4932 ? Initialize.fromSlice(in.body).id : RetryAck.fromSlice(in.body).id;
        assert (id == data.id) throw 413;
        if (!data.active) {
            assert (op == 0x494e4932) throw 413;
            data.active = true;
            contract.setData(data.toCell());
        }
        createMessage({dest:data.collection, value:grams("0.02"), bounce:BounceMode.NoBounce,
            body:Ack {id}}).send(SEND_MODE_PAY_FEES_SEPARATELY | SEND_MODE_BOUNCE_ON_ACTION_FAIL);
        return;
    }
    assert (data.active) throw 417;
    if (op == 0x2fcb26a2) {
        val request = GetStaticData.fromSlice(in.body);
        createMessage({dest:in.senderAddress, value:0, bounce:BounceMode.NoBounce,
            body:ReportStaticData {queryId:request.queryId, index:data.id, collection:data.collection}})
            .send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE);
        return;
    }
    if (op == 0x46574432) {
        assert (in.senderAddress == data.collection) throw 413;
        val msg = FundOffer.fromSlice(in.body);
        // A canceled nonce cannot be reused with different sale terms under a signed accept.
        val key = beginCell().storeAddress(msg.buyer).storeUint(msg.nonce,64).storeUint(msg.epoch,64)
            .storeCoins(msg.price).storeUint(msg.saleBps,16).storeAddress(msg.treasury).endCell().hash();
        assert (msg.buyer != data.owner && msg.epoch == data.epoch && msg.price > 0 && msg.saleBps <= 10000) throw 416;
        assert (in.valueCoins >= msg.price + msg.fee + OFFER_STORAGE + grams("0.03")) throw 412;
        assert (data.offers.addIfNotExists(key, Offer {buyer:msg.buyer, treasury:msg.treasury,
            price:msg.price, saleBps:msg.saleBps, epoch:msg.epoch}.toCell())) throw 411;
        data.escrow += msg.price;
        contract.setData(data.toCell());
        reserveGramsOnBalance(msg.price + OFFER_STORAGE, RESERVE_MODE_INCREASE_BY_ORIGINAL_BALANCE | RESERVE_MODE_BOUNCE_ON_ACTION_FAIL);
        pay(msg.treasury, msg.fee, SEND_MODE_BOUNCE_ON_ACTION_FAIL);
        change(msg.buyer, SEND_MODE_BOUNCE_ON_ACTION_FAIL);
        return;
    }
    if (op == 0x41434332 || op == 0x43414e32) {
        val accepting = op == 0x41434332;
        val key = accepting ? AcceptOffer.fromSlice(in.body).key : CancelOffer.fromSlice(in.body).key;
        val offer = data.offers.mustGet(key,417).load();
        assert (accepting ? in.senderAddress == data.owner && offer.epoch == data.epoch : in.senderAddress == offer.buyer) throw 413;
        assert (in.valueCoins >= ACTION_ALLOWANCE) throw 412;
        val before = contract.getOriginalBalance() - in.valueCoins;
        assert (before >= data.escrow) throw 412;
        reserveGramsOnBalance(before - offer.price, RESERVE_MODE_EXACT_AMOUNT);
        if (accepting) {
            val fee = mulDivFloor(offer.price, offer.saleBps, 10000);
            pay(data.owner, offer.price - fee);
            pay(offer.treasury, fee);
            data.owner = offer.buyer;
            data.epoch += 1;
            data.lastSale = Sale {key}.toCell();
        } else {
            pay(offer.buyer, offer.price);
        }
        data.offers.delete(key);
        data.escrow -= offer.price;
        contract.setData(data.toCell());
        change(in.senderAddress);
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
    assert (in.valueCoins >= transfer.forwardAmount + ACTION_ALLOWANCE) throw 412;
    reserveGramsOnBalance(0, RESERVE_MODE_INCREASE_BY_ORIGINAL_BALANCE);
    if (transfer.forwardAmount > 0) {
        createMessage({dest:transfer.newOwner, value:transfer.forwardAmount, bounce:BounceMode.NoBounce,
            body:OwnershipAssigned {queryId:transfer.queryId, previousOwner:data.owner,
                forwardPayload:transfer.forwardPayload}}).send(SEND_MODE_PAY_FEES_SEPARATELY);
    }
    if (transfer.responseDestination != null) {
        createMessage({dest:transfer.responseDestination!, value:0, bounce:BounceMode.NoBounce,
            body:Excesses {queryId:transfer.queryId}}).send(SEND_MODE_CARRY_ALL_BALANCE);
    }
    if (transfer.newOwner != data.owner) {
        data.owner = transfer.newOwner;
        data.epoch += 1;
    }
    contract.setData(data.toCell());
}

get fun get_nft_data(): (int, int, address, address, cell) {
    val d = ItemData.fromCell(contract.getData());
    return (d.active ? -1 : 0, d.id, d.collection, d.owner, d.art);
}
get fun get_drawing_name(): cell { return ItemData.fromCell(contract.getData()).handle; }
get fun get_market(): (address, int, coins, int) {
    val d = ItemData.fromCell(contract.getData());
    return (d.owner, d.epoch, d.escrow, d.lastSale == null ? -1 : d.lastSale!.load().key);
}
get fun get_offer(key: uint256): (int, cell) {
    val e = ItemData.fromCell(contract.getData()).offers.get(key);
    return e.isFound ? (1, e.loadValue()) : (0, createEmptyCell());
}
get fun next_offer(after: int): (int, cell) {
    val offers = ItemData.fromCell(contract.getData()).offers;
    val e = after == -1 ? offers.findFirst() : offers.findKeyGreater(after);
    return e.isFound ? (e.getKey(), e.loadValue()) : (-1, createEmptyCell());
}
