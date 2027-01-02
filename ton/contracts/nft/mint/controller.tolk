import "../messages"
import "../validation-messages"
import "validation"
import "issuance"
import "registry"
import "quote"
import "retirement"

const RECOVERY = grams("0.05")
struct (0x52435652) Recover { seq:uint64; payer:address }
struct (0x44524149) Drain { revision:uint64; paused:bool }
struct (0x50524953) SetPricing { pricing:address }
struct (0x52454a32) Rejected { code:uint32; token:uint128 }
struct Terms {
    admin: address
    pricing: address
    validator: address
    revision: uint64
    // Original terms end here. Distributed deployments pin all drawing
    // registrars at creation; pricing and Validator rotations preserve them.
    routes:RemainingBitsAndRefs
}
fun Controller.registrar(self,id:uint256):address {
    var routes = self.terms.load().routes;
    if (routes.isEmpty()) { return self.collection; }
    val issuers = map<uint8,address>.fromSlice(routes);
    return issuers.mustGet((id>>252) as uint8,413);
}
struct Allocation {
    pricing:address
    agreement:Cell<Agreement>
    unit:coins
    token:uint128
    template:uint256?
}
struct Payment {
    allocation: Cell<Allocation>
    payer: address
    treasury: address
    validator: address
    price: coins
    expires: uint32
}
struct Request {
    payment: Cell<Payment>
    id: uint256
    submitted: bool
    validatorBalances:Cell<Balances>? = null
    registration:Cell<Registration>? = null
    due:uint32
}
struct Controller {
    collection: address
    terms: Cell<Terms>
    seq: uint64
    escrow: coins
    requests: map<uint64,Cell<Request>>
    paused:bool
    successor:address?
    permits:map<uint64,uint256>
    instance:uint32
    reserved:coins
    deadlines:map<uint96,bool>
}

fun deadlineKey(seq:uint64,due:uint32):uint96 {
    return (due << 64) | seq;
}

// One allowance per open request, taken from its existing execution
// budget. Ordinary settlement returns it. A later admission may spend it
// once, never the incoming payer's principal or another request's reserve.
fun Controller.wake(mutate self,base:coins):coins {
    val first = self.deadlines.findFirst();
    if (!first.isFound || base < self.escrow + self.reserved) { return 0; }
    val key = first.getKey();
    if (key >> 64 > blockchain.now()) { return 0; }
    val seq = key & 0xffffffffffffffff;
    val payer = self.requests.mustGet(seq,417).load().payment.load().payer;
    self.deadlines.delete(key);
    self.reserved -= RECOVERY;
    createMessage({dest:contract.getAddress(),bounce:BounceMode.NoBounce,value:RECOVERY,
        body:Recover {seq,payer}}).send(0);
    return RECOVERY;
}

// An issued NFT can only advance to payout, never back to a refund.
// Pricing gets a funded calculation request, not the escrowed mint price.
fun Controller.calculate(self,seq:uint64,req:Request,before:coins) {
    val p = req.payment.load();
    val a = p.allocation.load();
    assert (before >= self.escrow+self.reserved) throw 412;
    reserveGramsOnBalance(before,RESERVE_MODE_EXACT_AMOUNT);
    createMessage({dest:a.pricing,value:0,bounce:BounceMode.RichBounceOnlyRootCell,
        body:Calculate {seq,payer:p.payer,price:p.price,controllerFree:before-self.escrow-self.reserved,
            validator:req.validatorBalances!,registry:req.registration!.load().facts,
            snapshot:a.agreement.load().snapshot}}).send(SEND_MODE_CARRY_ALL_BALANCE);
}

fun settle(mutate c: Controller, seq:uint64, request:Request, incoming:coins, error:int, split:Cell<Split>? = null) {
    val p = request.payment.load();
    var before = contract.getOriginalBalance() - incoming;
    assert (before >= c.escrow+c.reserved) throw 412;
    if (c.deadlines.delete(deadlineKey(seq,request.due))) {
        c.reserved -= RECOVERY;
        before -= RECOVERY;
    }
    c.escrow -= p.price;
    c.requests.delete(seq);
    c.permits.delete(seq);
    contract.setData(c.toCell());
    val allocation = p.allocation.load();
    if (error != 0) {
        reserveGramsOnBalance(before-p.price,RESERVE_MODE_EXACT_AMOUNT);
        createMessage({dest:p.payer,value:p.price,bounce:BounceMode.NoBounce,
            body:Rejected {code:error as uint32,token:allocation.token}}).send(SEND_MODE_PAY_FEES_SEPARATELY);
    } else {
        // Only the original Pricing may choose amounts. Destinations come
        // exclusively from authenticated admission and Collection records.
        val destinations = request.registration!.load().destinations;
        val f = split!.load();
        val grants = f.collection+f.controller+f.validator+f.workers+f.pricing+f.drawings+f.names;
        assert (grants <= allocation.agreement.load().cap && f.treasury+grants == p.price) throw 412;
        reserveGramsOnBalance(before-p.price+f.controller,RESERVE_MODE_EXACT_AMOUNT);
        pay(p.treasury,f.treasury);
        pay(c.collection,f.collection);
        pay(p.validator,f.validator);
        if (f.workers > 0) {
            createMessage({dest:p.validator,value:f.workers,bounce:BounceMode.NoBounce,
                body:FundWorkers {}}).send(SEND_MODE_PAY_FEES_SEPARATELY);
        }
        pay(allocation.pricing,f.pricing);
        pay(destinations.drawings,f.drawings);
        pay(destinations.names,f.names);
    }
    if (error == 0 && allocation.token != 0) {
        createMessage({dest:p.payer,value:0,bounce:BounceMode.NoBounce,
            body:Minted {token:allocation.token,id:request.id}}).send(SEND_MODE_CARRY_ALL_BALANCE);
    } else { change(p.payer); }
}

fun onBouncedMessage(in: InMessageBounced) {
    if (in.bouncedBody.preloadUint(32) != 0xfffffffe) { return; }
    var body = RichBounceBody.fromSlice(in.bouncedBody).originalBody.beginParse();
    val op = body.loadUint(32);
    val seq = body.loadUint(64);
    var c = Controller.fromCell(contract.getData());
    if (op == 0x46414354) {
        // A failed calculation is retryable. Never reject the installed NFT.
        returnMessageFunds(body.loadAddress());
        return;
    }
    val entry = c.requests.get(seq);
    if (!entry.isFound) {
        if (op == 0x49534654 && in.senderAddress == c.registrar(body.loadUint(256))) {
            returnMessageFunds(body.loadAddress());
        }
        return;
    }
    val req = entry.loadValue().load();
    if (req.registration != null) { returnMessageFunds(req.payment.load().payer); return; }
    if (req.submitted) {
        assert (op == 0x49534654 && in.senderAddress == c.registrar(req.id) && body.loadUint(256) == req.id) throw 413;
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
    if (op == 0x50554c53) {
        val msg = Pulse.fromSlice(in.body);
        assert (in.senderAddress == c.collection) throw 413;
        if (c.wake(contract.getOriginalBalance()-in.valueCoins) != 0) {
            contract.setData(c.toCell());
            if (!c.deadlines.isEmpty()) {
                createMessage({dest:c.collection,value:0,bounce:BounceMode.NoBounce,
                    body:More {epoch:msg.epoch}}).send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE);
            }
        }
        return;
    }
    if (op == 0x52435652) {
        val msg = Recover.fromSlice(in.body);
        // Funded retries remain possible even after a Controller switch.
        assert (in.senderAddress == contract.getAddress() || in.valueCoins >= RECOVERY) throw 412;
        val entry = c.requests.get(msg.seq);
        if (!entry.isFound) {
            returnMessageFunds(in.senderAddress == contract.getAddress() ? msg.payer : in.senderAddress);
            return;
        }
        val req = entry.loadValue().load();
        val p = req.payment.load();
        assert (msg.payer == p.payer && blockchain.now() >= req.due) throw 417;
        if (req.registration != null) {
            c.calculate(msg.seq,req,contract.getOriginalBalance()-in.valueCoins);
        } else if (req.submitted) {
            // Only an authenticated registration result can release a submitted request.
            createMessage({dest:c.registrar(req.id),value:0,bounce:BounceMode.NoBounce,
                body:Reconcile {request:msg.seq,id:req.id,due:req.due}}).send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE);
        } else {
            createMessage({dest:p.validator,value:grams("0.036"),bounce:BounceMode.NoBounce,
                body:SweepWorkers {payer:p.payer}}).send(0);
            settle(mutate c,msg.seq,req,in.valueCoins,417);
        }
        return;
    }
    if (op == 0x52455452) {
        assert (in.senderAddress == terms.admin && c.paused) throw 413;
        assert (c.requests.isEmpty() && c.escrow == 0 && c.permits.isEmpty() &&
            c.reserved == 0 && c.deadlines.isEmpty()) throw 412;
        c.successor = retirementTarget(in.body,c.successor);
        contract.setData(c.toCell());
        migrate(c.successor!,grams("0.02"),in.valueCoins);
        return;
    }
    if (op == 0x44524149) {
        val msg = Drain.fromSlice(in.body);
        assert (in.senderAddress == terms.admin) throw 413;
        assert (c.successor == null && terms.revision == msg.revision && c.paused != msg.paused) throw 416;
        c.paused = msg.paused;
        terms.revision += 1;
        c.terms = terms.toCell();
        contract.setData(c.toCell());
        returnMessageFunds(in.senderAddress);
        return;
    }
    if (op == 0x56414c32 || op == 0x50524953) {
        assert (!c.paused) throw 416;
        assert (in.senderAddress == terms.admin) throw 413;
        val next = op == 0x56414c32 ? SetValidator.fromSlice(in.body).validator : SetPricing.fromSlice(in.body).pricing;
        assert (next.getWorkchain() == 0 && next != contract.getAddress()) throw 416;
        if (op == 0x56414c32) { terms.validator = next; }
        else { terms.pricing = next; }
        terms.revision += 1;
        c.terms = terms.toCell();
        contract.setData(c.toCell());
        returnMessageFunds(in.senderAddress);
        return;
    }
    if (op == 0x50524943 || op == 0x504d494e) {
        assert (in.senderAddress == terms.pricing) throw 413;
        var token:uint128 = 0;
        var msg:Priced;
        if (op == 0x504d494e) {
            val tracked = MintPrice.fromSlice(in.body);
            msg = tracked.terms.load();
            assert (tracked.payer == msg.payer && tracked.token != 0) throw 416;
            token = tracked.token;
        } else { msg = Priced.fromSlice(in.body); }
        assert (!c.paused && msg.route == terms.revision && blockchain.now() < msg.expires) throw 416;
        assert (msg.unit > 0 && msg.agreement.load().cap <= msg.price) throw 416;
        // A template commitment is routing information, not artwork.
        // Leave the validator input and the original drain permit distinct.
        var draft = msg.submission;
        var template:uint256? = null;
        if (draft.beginParse().remainingBitsCount() == 256) {
            val bound = BoundDraft.fromCell(draft);
            template = bound.template;
            draft = bound.draft.toCell();
        }
        val allocation = Allocation {pricing:in.senderAddress,agreement:msg.agreement,unit:msg.unit,token,template};
        val payment = Payment {allocation:allocation.toCell(),payer:msg.payer,treasury:msg.treasury,validator:terms.validator,
            price:msg.price,expires:msg.expires};
        assert (in.valueCoins > msg.price+RECOVERY) throw 412;
        val spent = c.wake(contract.getOriginalBalance()-in.valueCoins);
        c.seq += 1;
        c.reserved += RECOVERY;
        c.deadlines.set(deadlineKey(c.seq,msg.expires),true);
        c.requests.set(c.seq,Request {payment:payment.toCell(),id:0,submitted:false,due:msg.expires}.toCell());
        c.permits.set(c.seq,Permit {owner:msg.payer,unit:msg.unit,draft:msg.submission}.toCell().hash());
        c.escrow += msg.price;
        contract.setData(c.toCell());
        reserveGramsOnBalance(msg.price+RECOVERY-spent,RESERVE_MODE_INCREASE_BY_ORIGINAL_BALANCE);
        createMessage({dest:terms.validator,value:0,bounce:BounceMode.RichBounceOnlyRootCell,
            body:Check {seq:c.seq,payer:msg.payer,art:draft}})
            .send(SEND_MODE_CARRY_ALL_BALANCE | SEND_MODE_BOUNCE_ON_ACTION_FAIL);
        return;
    }
    if (op == 0x444f4e49) {
        val msg = Issued.fromSlice(in.body);
        assert (in.senderAddress == c.registrar(msg.id)) throw 413;
        val entry = c.requests.get(msg.request);
        if (!entry.isFound) {
            if (msg.pages != null) {
                val owner = Registration.fromCell(msg.pages!).owner;
                if (owner != null) { returnMessageFunds(owner!); }
            }
            return;
        }
        var req = entry.loadValue().load();
        assert (req.submitted && req.id == msg.id) throw 413;
        if (req.registration != null) { returnMessageFunds(req.payment.load().payer); return; }
        if (msg.pages == null) {
            settle(mutate c,msg.request,req,in.valueCoins,415);
            return;
        }
        req.registration = msg.pages! as Cell<Registration>;
        // Reuse the original recovery allowance if it has not been spent.
        val automatic = c.deadlines.delete(deadlineKey(msg.request,req.due));
        req.due = blockchain.now()+3600;
        if (automatic) { c.deadlines.set(deadlineKey(msg.request,req.due),true); }
        c.requests.set(msg.request,req.toCell());
        contract.setData(c.toCell());
        c.calculate(msg.request,req,contract.getOriginalBalance()-in.valueCoins);
        return;
    }
    if (op == 0x53504c54) {
        val msg = Distribution.fromSlice(in.body);
        val entry = c.requests.get(msg.seq);
        if (!entry.isFound) {
            if (in.valueCoins >= grams("0.001")) { returnMessageFunds(msg.payer); }
            return;
        }
        val req = entry.loadValue().load();
        val p = req.payment.load();
        assert (req.registration != null && in.senderAddress == p.allocation.load().pricing &&
            msg.payer == p.payer) throw 413;
        settle(mutate c,msg.seq,req,in.valueCoins,0,msg.split);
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
    assert (op == 0x44454349) throw 414;
    val msg = Decision.fromSlice(in.body);
    val entry = c.requests.get(msg.seq);
    if (!entry.isFound) { returnMessageFunds(msg.payer); return; }
    var req = entry.loadValue().load();
    val p = req.payment.load();
    assert (!req.submitted && p.validator == in.senderAddress && p.payer == msg.payer) throw 413;
    val error:int = blockchain.now() >= p.expires ? 417 : msg.code;
    if (error != 0) {
        settle(mutate c,msg.seq,req,in.valueCoins,error);
        return;
    }
    var issue = Issue.fromCell(msg.issue!);
    val allocation = p.allocation.load();
    issue.unit = allocation.unit;
    assert (issue.request == msg.seq && issue.owner == p.payer) throw 413;
    req.id = issue.id;
    req.submitted = true;
    req.validatorBalances = msg.balances!;
    c.deadlines.delete(deadlineKey(msg.seq,req.due));
    req.due = blockchain.now()+2*DELIVERY_WINDOW;
    c.deadlines.set(deadlineKey(msg.seq,req.due),true);
    c.requests.set(msg.seq,req.toCell());
    contract.setData(c.toCell());
    createMessage({dest:c.registrar(req.id),value:0,bounce:BounceMode.RichBounceOnlyRootCell,
        body:ReportIssue {request:msg.seq,id:req.id,owner:p.payer,template:allocation.template,issue:issue.toCell()}})
        .send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE);
}

// Unsigned migration plans compare the service role and its authority
// (Collection for Controllers); workers only return funds to their parent.
get fun get_migration():(int,address,bool) {
    val s = Controller.fromCell(contract.getData());
    return (0x4354524c,s.collection,s.successor != null);
}
get fun get_instance():int { return Controller.fromCell(contract.getData()).instance; }
get fun get_successor():address? { return Controller.fromCell(contract.getData()).successor; }
struct Snapshot { permits:map<uint64,uint256> }
get fun get_drain():(bool,cell) {
    val c = Controller.fromCell(contract.getData());
    // After the admission barrier this set can only shrink. Include submitted
    // requests: their Issue messages may not have reached the Collection yet.
    return (c.paused,Snapshot {permits:c.permits}.toCell());
}
get fun get_config(): (int,address,address,address,address,bool) {
    val c = Controller.fromCell(contract.getData());
    val t = c.terms.load();
    return (t.revision,t.admin,t.pricing,t.validator,c.collection,c.paused);
}
get fun get_validator(): address { return Controller.fromCell(contract.getData()).terms.load().validator; }
get fun get_mint_request(seq:uint64): (address,coins,int,address,bool,int) {
    val req = Controller.fromCell(contract.getData()).requests.mustGet(seq,417).load();
    val p = req.payment.load();
    return (p.payer,p.price,p.expires,p.validator,req.submitted,req.id);
}
get fun get_recovery(seq:uint64):(address,int,bool,int) {
    val c = Controller.fromCell(contract.getData());
    val req = c.requests.mustGet(seq,417).load();
    return (req.payment.load().payer,req.due,c.deadlines.exists(deadlineKey(seq,req.due)),blockchain.now());
}
get fun get_escrow(): coins { return Controller.fromCell(contract.getData()).escrow; }
