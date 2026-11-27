import "messages"

// Immutable ownership for the validation sandbox; transfer/sale is out of scope.
fun onInternalMessage(in: InMessage) {
    val data = ItemData.fromCell(contract.getData());
    assert (in.senderAddress == data.collection) throw 413;
    Initialize.fromSlice(in.body);
    createMessage({dest: data.collection, value: grams("0.01"), bounce: BounceMode.NoBounce,
        body: Ack {id: data.id}}).send(SEND_MODE_PAY_FEES_SEPARATELY);
}

get fun get_nft_data(): (int, int, address, address, cell) {
    val d = ItemData.fromCell(contract.getData());
    return (-1, d.id, d.collection, d.owner, d.art);
}
