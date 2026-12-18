import "../messages"
import "quote"
import "retirement"
import "@stdlib/gas-payments"

struct (0x504f4c59) Policy { treasury:address; price:coins; paused:bool; funding:Cell<Funding>? }
struct Pricing {
    admin:address
    treasury:address
    revision:uint64
    price:coins
    paused:bool
    funding:Cell<Funding>
    successor:address?
    instance:uint32
}

// Quote in nanotons per distinct cell. A full cell bounds bit rent even
// when the network charges for bits. Round up each year, not each second.
fun storageUnit(policy:Funding):coins {
    assert (policy.years > 0) throw 416;
    return calculateStorageFee(0,31536000,1023,1) * policy.years;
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
    if (in.body.preloadUint(32) == 0x52455452) {
        assert (in.senderAddress == terms.admin && terms.paused) throw 413;
        terms.successor = retirementTarget(in.body,terms.successor);
        contract.setData(terms.toCell());
        migrate(terms.successor!,grams("0.02"),in.valueCoins);
        return;
    }
    assert (terms.successor == null) throw 416;
    if (in.body.preloadUint(32) == 0x504f4c59) {
        assert (in.senderAddress == terms.admin) throw 413;
        val msg = Policy.fromSlice(in.body);
        assert (msg.treasury.getWorkchain() == 0 && msg.treasury != contract.getAddress()) throw 416;
        if (msg.funding != null) { terms.funding = msg.funding!; }
        val policy = terms.funding.load();
        assert (policy.total() <= msg.price && policy.years > 0) throw 416;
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
    val policy = terms.funding.load();
    assert (in.valueCoins > terms.price && policy.total() <= terms.price) throw 412;
    createMessage({dest:quote.controller,value:0,bounce:BounceMode.RichBounceOnlyRootCell,
        body:Priced {payer:in.senderAddress,treasury:terms.treasury,price:terms.price,
            unit:storageUnit(policy),funding:terms.funding,route:quote.route,expires:blockchain.now()+3600,submission:quote.submission}})
        .send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE | SEND_MODE_BOUNCE_ON_ACTION_FAIL);
}
// Unsigned migration plans compare the service role and its authority
// (Collection for Controllers); workers only return funds to their parent.
get fun get_migration():(int,address,bool) {
    val s = Pricing.fromCell(contract.getData());
    return (0x50524943,s.admin,s.successor != null);
}
get fun get_instance():int { return Pricing.fromCell(contract.getData()).instance; }
get fun get_successor():address? { return Pricing.fromCell(contract.getData()).successor; }
get fun get_quote():(int,address,coins,bool,coins,coins,int,cell) {
    val t = Pricing.fromCell(contract.getData());
    val policy = t.funding.load();
    return (t.revision,t.treasury,t.price,t.paused,policy.total(),storageUnit(policy),policy.years,t.funding);
}
