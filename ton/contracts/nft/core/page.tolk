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
    var reading:Cell<Reading>? = null;
    if (found.isFound) {
        var entry = found.loadValue();
        reading = entry.loadAny<Reading>().toCell();
        value = beginCell().storeSlice(entry).endCell();
        if (msg.value != null) { assert (msg.value!.hash() == value!.hash()) throw 411; }
    } else if (msg.value != null && page.count < PAGE_SIZE) {
        value = msg.value;
        page.count += 1;
        // Saturate large donations rather than blocking a permanent write.
        val balance = max(0,contract.getOriginalBalance()-in.valueCoins);
        reading = Reading {ordinal:page.count as uint14,micrograms:min((balance+999)/1000,(1<<41)-1)}.toCell();
        val record = beginCell().storeSlice(reading!.beginParse()).storeSlice(value!.beginParse()).endCell();
        page.entries.set(msg.key,record.beginParse());
        contract.setData(page.toCell());
    }
    createMessage({dest:page.collection,value:0,bounce:BounceMode.NoBounce,
        body:Result {cursor,reading,key:msg.key,full:page.count == PAGE_SIZE,value}})
        .send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE);
}

get fun lookup(key:uint256):(int,bool) {
    val page = Page.fromCell(contract.getData());
    assert (page.count > 0) throw 417;
    val entry = page.entries.get(key);
    // Name values are drawing IDs. Drawing values are settlement receipts.
    val value = !entry.isFound ? -1 : entry.loadValue().remainingBitsCount() == 55+256
        ? entry.loadValue().skipBits(55).loadUint(256) : 2;
    return (value,page.count == PAGE_SIZE);
}
