import "../messages"
import "types"
import "bytes"

fun onInternalMessage(in: InMessage) {
    if (in.body.isEmpty()) { return; } // Anyone can replenish rent.
    var data = Drawing.fromCell(contract.getData());
    val op = in.body.preloadUint(32);
    if (op == 0x494e5354) {
        val msg = Install.fromSlice(in.body);
        assert (!data.active && msg.issuance == data.issuance && in.senderAddress == data.collection) throw 413;
        val art = data.artwork.load();
        var pages = msg.pages.beginParse();
        data.chunks = createMapFromLowLevelDict<uint16,cell>(pages.loadDict());
        pages.assertEnd();
        data.count = art.pages;
        data.received = art.size;
    } else if (op == 0x50414745) {
        val msg = Upload.fromSlice(in.body);
        val art = data.artwork.load();
        assert (!data.active && data.received < art.size && msg.issuance == data.issuance) throw 417;
        assert (in.senderAddress == data.owner || in.senderAddress == data.collection) throw 413;
        assert (msg.index == data.count && msg.index < art.pages) throw 416;
        val length = partLength(msg.chunk);
        if (art.pages == 1) {
            var roots: array<cell> = [];
            roots.push(msg.chunk);
            assert (sha256Pages(roots,(length+126)/127,1) == data.id) throw 410;
        }
        data.received += length;
        data.count += 1;
        assert (data.received <= art.size && (data.count == art.pages) == (data.received == art.size)) throw 410;
        data.chunks.set(msg.index, msg.chunk);
        if (in.senderAddress != data.collection || data.count != art.pages) {
            contract.setData(data.toCell());
            return;
        }
        // The collection can initialize and seal a complete upload in one message.
    } else if (op == 0x5345414c || op == 0x41425254) {
        var body = in.body;
        body.loadUint(32);
        val issuance = body.loadUint(64);
        val id = body.loadUint(256);
        body.assertEnd();
        assert (in.senderAddress == data.collection && issuance == data.issuance && id == data.id) throw 413;
        if (op == 0x41425254 && !data.active) {
            data.chunks = [];
            data.received = 0;
            data.count = 0;
            data.issuance = 0;
            contract.setData(data.toCell());
            createMessage({dest:data.collection, value:0, bounce:BounceMode.NoBounce,
                body:Aborted {issuance:issuance, id:data.id}}).send(SEND_MODE_CARRY_ALL_BALANCE | SEND_MODE_DESTROY);
            return;
        }
    } else {
        assert (data.active) throw 417;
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
        return;
    }
    if (!data.active) {
        val art = data.artwork.load();
        assert (data.count == art.pages && data.received == art.size && commitment(data.chunks) == art.commitment) throw 410;
        data.active = true;
        contract.setData(data.toCell());
    }
    assert (in.valueCoins >= grams("0.03")) throw 412;
    createMessage({dest:data.collection, value:grams("0.02"), bounce:BounceMode.NoBounce,
        body:Sealed {issuance:data.issuance,id:data.id}}).send(SEND_MODE_PAY_FEES_SEPARATELY | SEND_MODE_BOUNCE_ON_ACTION_FAIL);
}

get fun get_nft_data(): (int, int, address, address, cell) {
    val d = Drawing.fromCell(contract.getData());
    return (d.active ? -1 : 0, d.id, d.collection, d.owner, d.artwork.load().name);
}
get fun get_drawing_info(): (int, cell, int, int, int) {
    val d = Drawing.fromCell(contract.getData());
    val art = d.artwork.load();
    return (d.id, art.name, art.size, art.pages, d.count);
}
get fun get_drawing_chunk(index: uint16): cell {
    val d = Drawing.fromCell(contract.getData());
    assert (d.active) throw 417;
    return d.chunks.mustGet(index,417);
}
