import "../messages"
import "../validation-messages"
import "../names"
import "types"
import "issuance"

struct (0x504f4c59) Policy { treasury:address; price:coins; paused:bool }
struct (0x52454a32) Rejected { code:uint32 }
struct Terms {
    admin: address
    treasury: address
    validator: address
    revision: uint64
    price: coins
    paused: bool
}
struct Payment {
    payer: address
    treasury: address
    validator: address
    price: coins
    expires: uint32
}
struct Request {
    payment: Cell<Payment>
    id: uint256
    key: uint256
    funding: coins
    submitted: bool
    artwork: Cell<Artwork>
    first: cell
}
struct Controller {
    collection: address
    terms: Cell<Terms>
    seq: uint64
    escrow: coins
    requests: map<uint64,Cell<Request>>
}

// This controller accepts one canonical page. Extend validation and funding
// policy in a replacement controller, not by changing registered items.
fun fundingFor(size:int): coins {
    return grams("0.08") + ((size+126)/127)*grams("0.001");
}

fun settle(mutate c: Controller, seq:uint64, request:Request, incoming:coins, error:int) {
    val p = request.payment.load();
    val before = contract.getOriginalBalance() - incoming;
    assert (before >= c.escrow) throw 412;
    c.escrow -= p.price;
    c.requests.delete(seq);
    contract.setData(c.toCell());
    reserveGramsOnBalance(before-p.price,RESERVE_MODE_EXACT_AMOUNT);
    if (error != 0) {
        createMessage({dest:p.payer,value:p.price,bounce:BounceMode.NoBounce,
            body:Rejected {code:error as uint32}}).send(SEND_MODE_PAY_FEES_SEPARATELY);
    } else {
        pay(p.treasury,p.price);
    }
    change(p.payer);
}

fun onBouncedMessage(in: InMessageBounced) {
    if (in.bouncedBody.preloadUint(32) != 0xfffffffe) { return; }
    var body = RichBounceBody.fromSlice(in.bouncedBody).originalBody.beginParse();
    val op = body.loadUint(32);
    val seq = body.loadUint(64);
    var c = Controller.fromCell(contract.getData());
    val entry = c.requests.get(seq);
    if (!entry.isFound) { return; }
    val req = entry.loadValue().load();
    if (req.submitted) {
        assert (op == 0x49535355 && in.senderAddress == c.collection && body.loadUint(256) == req.id) throw 413;
    } else {
        val p = req.payment.load();
        assert (op == 0x43484b21 && in.senderAddress == p.validator && body.loadAddress() == p.payer) throw 413;
    }
    settle(mutate c,seq,req,in.valueCoins,415);
}

fun onInternalMessage(in: InMessage) {
    if (in.body.isEmpty()) { return; }
    var c = Controller.fromCell(contract.getData());
    var terms = c.terms.load();
    val op = in.body.preloadUint(32);
    if (op == 0x56414c32 || op == 0x504f4c59) {
        assert (in.senderAddress == terms.admin) throw 413;
        if (op == 0x56414c32) {
            val next = SetValidator.fromSlice(in.body).validator;
            assert (next.getWorkchain() == 0 && next != contract.getAddress()) throw 416;
            terms.validator = next;
        } else {
            val msg = Policy.fromSlice(in.body);
            assert (msg.treasury.getWorkchain() == 0 && msg.treasury != contract.getAddress()) throw 416;
            terms.treasury = msg.treasury;
            terms.price = msg.price;
            terms.paused = msg.paused;
        }
        terms.revision += 1;
        c.terms = terms.toCell();
        contract.setData(c.toCell());
        returnMessageFunds(in.senderAddress);
        return;
    }
    if (op == 0x4d4e5432) {
        val msg = Mint.fromSlice(in.body);
        assert (!terms.paused && msg.revision == terms.revision) throw 416;
        val key = canonicalHandle(msg.handle).hash();
        val (size,id) = inspectPage(msg.art);
        val funding = fundingFor(size);
        assert (in.valueCoins >= terms.price + funding + grams("0.20")) throw 412;
        var chunks: map<uint16,cell> = [];
        chunks.set(0,msg.art);
        val artwork = Artwork {name:msg.handle,size:size as uint32,pages:1,commitment:commitment(chunks)};
        val payment = Payment {payer:in.senderAddress,treasury:terms.treasury,validator:terms.validator,
            price:terms.price,expires:blockchain.now()+3600};
        c.seq += 1;
        c.requests.set(c.seq,Request {payment:payment.toCell(),id,key,funding,submitted:false,
            artwork:artwork.toCell(),first:msg.art}.toCell());
        c.escrow += terms.price;
        contract.setData(c.toCell());
        reserveGramsOnBalance(terms.price + grams("0.01"),RESERVE_MODE_INCREASE_BY_ORIGINAL_BALANCE);
        createMessage({dest:terms.validator,value:0,bounce:BounceMode.RichBounceOnlyRootCell,
            body:Check {seq:c.seq,payer:in.senderAddress,art:msg.art}}).send(SEND_MODE_CARRY_ALL_BALANCE);
        return;
    }
    if (op == 0x444f4e49) {
        val msg = Issued.fromSlice(in.body);
        assert (in.senderAddress == c.collection) throw 413;
        val entry = c.requests.get(msg.request);
        if (!entry.isFound) { return; }
        val req = entry.loadValue().load();
        assert (req.submitted && req.id == msg.id) throw 413;
        settle(mutate c,msg.request,req,in.valueCoins,msg.success ? 0 : 415);
        return;
    }
    if (op == 0x45585021) {
        val seq = Reclaim.fromSlice(in.body).seq;
        val req = c.requests.mustGet(seq,417).load();
        val p = req.payment.load();
        // Once submitted, only a collection result or an authenticated bounce
        // can release the fee. A timeout is not proof that issuance failed.
        assert (!req.submitted && p.payer == in.senderAddress &&
            blockchain.now() >= p.expires && in.valueCoins >= ACTION_ALLOWANCE) throw 413;
        settle(mutate c,seq,req,in.valueCoins,417);
        return;
    }
    assert (op == 0x444f4e45) throw 414;
    val msg = Verdict.fromSlice(in.body);
    val entry = c.requests.get(msg.seq);
    if (!entry.isFound) { returnMessageFunds(msg.payer); return; }
    var req = entry.loadValue().load();
    val p = req.payment.load();
    assert (!req.submitted && p.validator == in.senderAddress && p.payer == msg.payer) throw 413;
    val error:int = blockchain.now() >= p.expires ? 417 : msg.code != 0 ? msg.code :
        msg.id != req.id ? 410 : in.valueCoins < req.funding + grams("0.09") ? 412 : 0;
    if (error != 0) {
        settle(mutate c,msg.seq,req,in.valueCoins,error);
        return;
    }
    req.submitted = true;
    c.requests.set(msg.seq,req.toCell());
    contract.setData(c.toCell());
    createMessage({dest:c.collection,value:0,bounce:BounceMode.RichBounceOnlyRootCell,
        body:Issue {request:msg.seq,id:req.id,owner:p.payer,key:req.key,funding:req.funding,
            artwork:req.artwork,first:req.first}}).send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE);
}

get fun get_config(): (int,address,address,coins,bool,address,address) {
    val c = Controller.fromCell(contract.getData());
    val t = c.terms.load();
    return (t.revision,t.admin,t.treasury,t.price,t.paused,t.validator,c.collection);
}
get fun get_validator(): address { return Controller.fromCell(contract.getData()).terms.load().validator; }
get fun get_mint_request(seq:uint64): (address,coins,int,address,bool,int) {
    val req = Controller.fromCell(contract.getData()).requests.mustGet(seq,417).load();
    val p = req.payment.load();
    return (p.payer,p.price,p.expires,p.validator,req.submitted,req.id);
}
get fun get_escrow(): coins { return Controller.fromCell(contract.getData()).escrow; }
