import "registry"
import "drawing"

// The address depends only on the Collection, drawing ID and this fixed
// initializer. Install the selected Item implementation exactly once;
// the deployed Item has no code replacement operation.
fun onInternalMessage(in:InMessage) {
    if (in.body.isEmpty()) { return; }
    val identity = Identity.fromCell(contract.getData());
    assert (in.senderAddress == identity.collection) throw 413;
    // A deployed Item answers Seal with Sealed. Only the uninstalled
    // initializer can attest absence, using its own shard's timestamp.
    val probing = in.body.preloadUint(32) == 0x5345414c;
    if (probing || blockchain.now() >= in.createdAt + DELIVERY_WINDOW) {
        var issuance:uint64;
        var owner:address? = null;
        if (probing) {
            val probe = Seal.fromSlice(in.body);
            assert (identity.id == probe.id) throw 410;
            issuance = probe.issuance;
        } else {
            // Return the original allowance even if an earlier absence
            // report already released the locks and refunded the price.
            val late = Activate.fromSlice(in.body);
            assert (identity.id == late.id) throw 410;
            issuance = late.issuance;
            owner = late.owner;
        }
        // Do not leave an empty initializer accruing rent, or sweep an
        // existing balance at a prefunded address.
        val mode = contract.getOriginalBalance() == in.valueCoins ?
            SEND_MODE_CARRY_ALL_BALANCE | SEND_MODE_DESTROY : SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE;
        createMessage({dest:identity.collection,value:0,bounce:BounceMode.NoBounce,
            body:Uninstalled {issuance,id:identity.id,observed:blockchain.now(),expiredOwner:owner}}).send(mode);
        return;
    }
    val msg = Activate.fromSlice(in.body);
    assert (identity.id == msg.id && msg.content.hash() == Artwork.fromCell(msg.artwork).commitment) throw 410;
    assert (msg.funding > 0 && in.valueCoins >= msg.funding + grams("0.01")) throw 412;
    contract.setData(Drawing {collection:identity.collection,id:identity.id,issuance:msg.issuance,
        owner:msg.owner,artwork:msg.artwork,content:msg.content}.toCell());
    contract.setCodePostponed(msg.template);
    reserveGramsOnBalance(msg.funding,RESERVE_MODE_INCREASE_BY_ORIGINAL_BALANCE);
    createMessage({dest:identity.collection,value:0,bounce:BounceMode.NoBounce,
        body:Sealed {issuance:msg.issuance,id:msg.id}})
        .send(SEND_MODE_CARRY_ALL_BALANCE | SEND_MODE_BOUNCE_ON_ACTION_FAIL);
}
