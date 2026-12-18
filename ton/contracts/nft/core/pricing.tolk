import "../messages"
import "quote"

struct (0x504f4c59) Policy { treasury:address; price:coins; paused:bool }
struct Pricing {
    admin:address
    treasury:address
    revision:uint64
    price:coins
    paused:bool
}

// The signed request binds both the quote revision and the intended controller.
// Only the returned message value is available for a failed handoff.
fun onBouncedMessage(in: InMessageBounced) {
    if (in.bouncedBody.preloadUint(32) != 0xfffffffe) { return; }
    var body = RichBounceBody.fromSlice(in.bouncedBody).originalBody.beginParse();
    if (body.loadUint(32) == 0x50524943) { returnMessageFunds(body.loadAddress()); }
}
fun onInternalMessage(in: InMessage) {
    if (in.body.isEmpty()) { return; }
    var terms = Pricing.fromCell(contract.getData());
    if (in.body.preloadUint(32) == 0x504f4c59) {
        assert (in.senderAddress == terms.admin) throw 413;
        val msg = Policy.fromSlice(in.body);
        assert (msg.treasury.getWorkchain() == 0 && msg.treasury != contract.getAddress()) throw 416;
        terms.treasury = msg.treasury;
        terms.price = msg.price;
        terms.paused = msg.paused;
        terms.revision += 1;
        contract.setData(terms.toCell());
        returnMessageFunds(in.senderAddress);
        return;
    }
    val quote = AcceptQuote.fromSlice(in.body);
    assert (!terms.paused && quote.revision == terms.revision) throw 416;
    assert (in.valueCoins > terms.price) throw 412;
    createMessage({dest:quote.controller,value:0,bounce:BounceMode.RichBounceOnlyRootCell,
        body:Priced {payer:in.senderAddress,treasury:terms.treasury,price:terms.price,
            route:quote.route,expires:blockchain.now()+3600,submission:quote.submission}})
        .send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE | SEND_MODE_BOUNCE_ON_ACTION_FAIL);
}
get fun get_quote():(int,address,coins,bool) {
    val t = Pricing.fromCell(contract.getData());
    return (t.revision,t.treasury,t.price,t.paused);
}
