import "registry"
import "types"

// The address depends only on the Collection, drawing ID and this fixed
// initializer. Install the selected Item implementation exactly once;
// the deployed Item has no code replacement operation.
fun onInternalMessage(in:InMessage) {
    if (in.body.isEmpty()) { return; }
    val identity = Identity.fromCell(contract.getData());
    assert (in.senderAddress == identity.collection) throw 413;
    val msg = Activate.fromSlice(in.body);
    assert (identity.id == msg.id && msg.content.hash() == Artwork.fromCell(msg.artwork).commitment) throw 410;
    assert (msg.funding >= grams("0.05") && in.valueCoins >= msg.funding) throw 412;
    contract.setData(Drawing {collection:identity.collection,id:identity.id,issuance:msg.issuance,
        owner:msg.owner,artwork:msg.artwork,content:msg.content}.toCell());
    contract.setCodePostponed(msg.template);
    reserveGramsOnBalance(msg.funding-grams("0.02"),RESERVE_MODE_INCREASE_BY_ORIGINAL_BALANCE);
    createMessage({dest:identity.collection,value:0,bounce:BounceMode.NoBounce,
        body:Sealed {issuance:msg.issuance,id:msg.id}})
        .send(SEND_MODE_CARRY_ALL_BALANCE | SEND_MODE_BOUNCE_ON_ACTION_FAIL);
}
