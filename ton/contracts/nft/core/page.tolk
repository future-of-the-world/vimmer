import "registry"

fun onInternalMessage(in:InMessage) {
    if (in.body.isEmpty()) { return; }
    var page = Page.fromCell(contract.getData());
    assert (in.senderAddress == page.collection) throw 413;
    val msg = Access.fromSlice(in.body);
    val cursor = msg.cursor;
    assert (page.path == pathFor(msg.key,byName(cursor.step),cursor.width)) throw 416;
    // A previously populated page must not silently restart empty after
    // storage expiry. Only the Collection can initialize a new path.
    assert (page.count > 0 || (msg.initialize && msg.value != null)) throw 417;
    val found = page.entries.get(msg.key);
    var value:cell? = null;
    var rent:coins = 0;
    if (found.isFound) {
        value = beginCell().storeSlice(found.loadValue()).endCell();
        if (msg.value != null) { assert (msg.value!.hash() == value!.hash()) throw 411; }
    } else if (msg.value != null && page.count < PAGE_SIZE) {
        value = msg.value;
        page.entries.set(msg.key,value!.beginParse());
        page.count += 1;
        contract.setData(page.toCell());
        rent = page.count == 1 ? grams("0.01") : grams("0.003");
    }
    reserveGramsOnBalance(rent,RESERVE_MODE_INCREASE_BY_ORIGINAL_BALANCE);
    createMessage({dest:page.collection,value:0,bounce:BounceMode.NoBounce,
        body:Result {cursor,key:msg.key,full:page.count == PAGE_SIZE,value}})
        .send(SEND_MODE_CARRY_ALL_BALANCE);
}

get fun lookup(key:uint256):(int,bool) {
    val page = Page.fromCell(contract.getData());
    assert (page.count > 0) throw 417;
    val entry = page.entries.get(key);
    // Name values are drawing IDs. Drawing values are settlement receipts.
    val value = !entry.isFound ? -1 : entry.loadValue().remainingBitsCount() == 256
        ? entry.loadValue().loadUint(256) : 2;
    return (value,page.count == PAGE_SIZE);
}
