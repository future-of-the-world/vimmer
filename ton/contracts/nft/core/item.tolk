import "../messages"
import "types"
import "bytes"

fun onInternalMessage(in: InMessage) {
    if (in.body.isEmpty()) { return; } // Anyone can replenish rent.
    var data = Drawing.fromCell(contract.getData());
    val op = in.body.preloadUint(32);
    if (op == 0x494e5354 || op == 0x5345414c) {
        assert (in.senderAddress == data.collection && in.valueCoins >= grams("0.03")) throw 413;
        if (op == 0x494e5354) {
            val msg = Install.fromSlice(in.body);
            assert (data.content == null && msg.issuance == data.issuance) throw 417;
            assert (msg.content.hash() == Artwork.fromCell(data.artwork).commitment) throw 410;
            data.content = msg.content;
            contract.setData(data.toCell());
        } else {
            // A retry can only acknowledge an already installed item.
            val msg = Seal.fromSlice(in.body);
            assert (data.content != null && msg.issuance == data.issuance && msg.id == data.id) throw 417;
        }
        createMessage({dest:data.collection, value:grams("0.02"), bounce:BounceMode.NoBounce,
            body:Sealed {issuance:data.issuance,id:data.id}}).send(SEND_MODE_PAY_FEES_SEPARATELY | SEND_MODE_BOUNCE_ON_ACTION_FAIL);
        return;
    }
    assert (data.content != null) throw 417;
    if (op == 0x2fcb26a2) {
        val request = GetStaticData.fromSlice(in.body);
        createMessage({dest:in.senderAddress, value:0, bounce:BounceMode.NoBounce,
            body:ReportStaticData {queryId:request.queryId, index:data.id, collection:data.collection}})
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
    }
    contract.setData(data.toCell());

}

get fun get_nft_data(): (int, int, address, address, cell) {
    val d = Drawing.fromCell(contract.getData());
    return (d.content != null ? -1 : 0, d.id, d.collection, d.owner, Artwork.fromCell(d.artwork).name);
}
get fun get_drawing_info(): (int, cell, int) {
    val d = Drawing.fromCell(contract.getData());
    val art = Artwork.fromCell(d.artwork);
    return (d.id, art.name, art.size);
}

// The response is a linear byte snake regardless of the stored tree layout.
get fun get_drawing_bytes(offset:int, length:int): cell {
    val d = Drawing.fromCell(contract.getData());
    assert (d.content != null && offset >= 0 && length > 0 && length <= 16384 &&
            offset + length <= Artwork.fromCell(d.artwork).size) throw 417;
    var parts = reverseLeaves(d.content!);
    var pieces: array<slice> = [];
    var skip = offset;
    var left = length;
    while (left > 0) {
        var node = parts.pop();
        // Only the final cell in the logical stream may be partial.
        val extent = (node.depth()+1)*127;
        if (skip >= extent) { skip -= extent; continue; }
        while (true) {
            var s = node.beginParse();
            val bytes = s.remainingBitsCount()/8;
            if (skip >= bytes) {
                skip -= bytes;
            } else {
                s.skipBits(skip*8);
                val take = min(bytes-skip,left);
                pieces.push(s.loadBits(take*8));
                left -= take;
                skip = 0;
            }
            if (left == 0 || s.remainingRefsCount() == 0) { break; }
            node = s.loadRef();
        }
    }
    var result = beginCell().storeSlice(pieces.pop()).endCell();
    while (pieces.size() > 0) {
        result = beginCell().storeSlice(pieces.pop()).storeRef(result).endCell();
    }
    return result;
}
