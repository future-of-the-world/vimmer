import "messages"
import "policy"
import "metadata"
import "names"

const OPERATING_RESERVE = grams("0.1")

struct Claim { owner: address; item: address; minted: bool; price: coins; handle: cell }
struct Registry {
    itemCode: cell
    claims: map<uint256, Claim>
    treasury: address
    pending: coins
    revenue: coins
    governance: Cell<Governance>
    seq: uint64
    requests: map<uint64, Cell<Request>>
}
struct Governance {
    admin: address
    active: uint32
    validators: map<uint32,address>
    price: coins
    activeName: uint32
    names: map<uint32,address>
    handles: map<uint256,uint256>
    nominees: Cell<Nominees>
}
struct Nominees { admin: address?; treasury: address? }
struct Naming { validator: address; version: uint32; handle: cell; approved: bool }
struct Request { owner: address; validator: address; version: uint32; price: coins; expires: uint32; art: cell; naming: Cell<Naming> }
struct Job { id: uint256; owner: address; art: cell }

fun issue(mutate r: Registry, job: Job, handle: cell, price: coins, expectedItem: address?) {
    val init: AutoDeployAddress = {stateInit: {code:r.itemCode,
        data: ItemData {id:job.id, collection:contract.getAddress(), owner:job.owner, art:job.art, handle}.toCell()}};
    if (expectedItem != null) {
        assert (init.addressMatches(expectedItem)) throw 413;
    } else {
        assert (r.claims.addIfNotExists(job.id, {owner:job.owner, item:init.calculateAddress(), minted:false, price, handle})) throw 411;
    }
    reserveGramsOnBalance(0, RESERVE_MODE_INCREASE_BY_ORIGINAL_BALANCE);
    createMessage({dest:init, value:grams("0.04"), bounce:BounceMode.Only256BitsOfBody,
        body: Initialize {}}).send(SEND_MODE_PAY_FEES_SEPARATELY);
    createMessage({dest:job.owner, value:0, bounce:BounceMode.NoBounce, body:createEmptyCell()}).send(SEND_MODE_CARRY_ALL_BALANCE);
    contract.setData(r.toCell());
}

fun reject(mutate r: Registry, seq: uint64, req: Request, code: int) {
    r.requests.delete(seq);
    r.pending -= req.price;
    contract.setData(r.toCell());
    reserveGramsOnBalance(req.price, RESERVE_MODE_INCREASE_BY_ORIGINAL_BALANCE | RESERVE_MODE_NEGATE_AMOUNT);
    createMessage({dest:req.owner, value:0, bounce:BounceMode.NoBounce, body:Rejected {code}})
        .send(SEND_MODE_CARRY_ALL_BALANCE);
}

fun onBouncedMessage(in: InMessageBounced) {
    // Item initialization uses a short bounce and its separate retry protocol.
    if (in.bouncedBody.preloadUint(32) != 0xfffffffe) { return; }
    var body = RichBounceBody.fromSlice(in.bouncedBody).originalBody.beginParse();
    val op = body.loadUint(32);
    if (op != 0x43484b21 && op != 0x4e43484b) { return; }
    val seq = body.loadUint(64);
    var r = Registry.fromCell(contract.getData());
    val entry = r.requests.get(seq);
    if (entry.isFound) {
        val req = entry.loadValue().load();
        val n = req.naming.load();
        assert (op == 0x43484b21 ? n.approved && req.validator == in.senderAddress :
            !n.approved && n.validator == in.senderAddress) throw 413;
        reject(mutate r,seq,req,415);
    } else {
        val payer = body.loadAddress();
        createMessage({dest:payer, value:0, bounce:BounceMode.NoBounce, body:createEmptyCell()})
            .send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE);
    }
}

fun onInternalMessage(in: InMessage) {
    if (in.body.isEmpty()) { return; }
    val op = in.body.preloadUint(32);
    if (op == 0x57495448) {
        var r = Registry.fromCell(contract.getData());
        assert (in.senderAddress == r.treasury) throw 413;
        val amount = WithdrawRevenue.fromSlice(in.body).amount;
        assert (amount > 0 && amount <= r.revenue) throw 412;
        // Do not count the request attachment as backing for liabilities or rent.
        val balanceBeforeRequest = contract.getOriginalBalance() - in.valueCoins;
        assert (balanceBeforeRequest >= OPERATING_RESERVE + r.pending + r.revenue) throw 412;
        reserveGramsOnBalance(balanceBeforeRequest - amount, RESERVE_MODE_EXACT_AMOUNT);
        // Pay exactly the principal, then return unused request funding. Do not
        // ignore action errors: a failed send must not commit the ledger debit.
        createMessage({dest:r.treasury, value:amount, bounce:BounceMode.NoBounce, body:createEmptyCell()})
            .send(SEND_MODE_PAY_FEES_SEPARATELY);
        createMessage({dest:r.treasury, value:0, bounce:BounceMode.NoBounce, body:createEmptyCell()})
            .send(SEND_MODE_CARRY_ALL_BALANCE);
        r.revenue -= amount;
        contract.setData(r.toCell());
    } else if (op == 0x41434b21) {
        var r = Registry.fromCell(contract.getData());
        val id = Ack.fromSlice(in.body).id;
        var claim = r.claims.mustGet(id,413);
        assert (claim.item == in.senderAddress) throw 413;
        if (!claim.minted) {
            r.pending -= claim.price;
            r.revenue += claim.price;
            claim.minted = true;
            r.claims.set(id,claim);
            contract.setData(r.toCell());
        }
        // Return any unused acknowledgment funding as well as the initial excess.
        createMessage({dest:claim.owner, value:0, bounce:BounceMode.NoBounce, body:createEmptyCell()})
            .send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE);
    } else {
        var r = Registry.fromCell(contract.getData());
        var g = r.governance.load();
        if (op == 0x50524345) {
            assert (in.senderAddress == g.admin) throw 413;
            g.price = SetPrice.fromSlice(in.body).price;
            r.governance = g.toCell(); contract.setData(r.toCell());
        } else if (op == 0x41444d2b || op == 0x5452532b || op == 0x41444d21 || op == 0x54525321) {
            var n = g.nominees.load();
            if (op == 0x41444d2b) {
                assert (in.senderAddress == g.admin) throw 413;
                n.admin = NominateAdmin.fromSlice(in.body).successor;
                assert (n.admin != r.treasury) throw 413;
            } else if (op == 0x5452532b) {
                assert (in.senderAddress == r.treasury) throw 413;
                n.treasury = NominateTreasury.fromSlice(in.body).successor;
                assert (n.treasury != g.admin) throw 413;
            } else if (op == 0x41444d21) {
                assert (n.admin != null && in.senderAddress == n.admin! && in.senderAddress != r.treasury) throw 413;
                g.admin = in.senderAddress; n.admin = null;
            } else {
                assert (n.treasury != null && in.senderAddress == n.treasury! && in.senderAddress != g.admin) throw 413;
                r.treasury = in.senderAddress; n.treasury = null;
            }
            g.nominees = n.toCell(); r.governance = g.toCell(); contract.setData(r.toCell());
        } else if (op == 0x4e504c2b || op == 0x4e504c21) {
            assert (in.senderAddress == g.admin) throw 413;
            if (op == 0x4e504c2b) {
                val msg = RegisterNamePolicy.fromSlice(in.body);
                assert (msg.version > 0 && g.names.addIfNotExists(msg.version,msg.validator)) throw 411;
            } else {
                val v = ActivateNamePolicy.fromSlice(in.body).version;
                assert (v == 0 || g.names.exists(v)) throw 416;
                g.activeName = v;
            }
            r.governance = g.toCell(); contract.setData(r.toCell());
        } else if (op == 0x504f4c2b || op == 0x504f4c21) {
            assert (in.senderAddress == g.admin) throw 413;
            if (op == 0x504f4c2b) {
                val msg = RegisterPolicy.fromSlice(in.body);
                assert (msg.version > 0 && g.validators.addIfNotExists(msg.version,msg.validator)) throw 411;
            } else {
                val version = ActivatePolicy.fromSlice(in.body).version;
                assert (version == 0 || g.validators.exists(version)) throw 416;
                g.active = version;
            }
            r.governance = g.toCell();
            contract.setData(r.toCell());
        } else if (op == 0x4e4d4e54) {
            val msg = Mint.fromSlice(in.body);
            assert (msg.version != 0 && msg.version == g.active) throw 416;
            assert (msg.nameVersion != 0 && msg.nameVersion == g.activeName && msg.price == g.price) throw 416;
            assert (in.valueCoins >= msg.price + grams("0.12")) throw 412;
            val handle = canonicalHandle(msg.handle);
            assert (!g.handles.exists(handle.hash())) throw 411;
            val naming = Naming {validator:g.names.mustGet(msg.nameVersion), version:msg.nameVersion, handle, approved:false};
            val validator = g.validators.mustGet(msg.version);
            r.seq += 1;
            r.requests.set(r.seq, Request {owner:in.senderAddress, validator, version:msg.version,
                price:msg.price, expires:blockchain.now()+3600, art:msg.art, naming:naming.toCell()}.toCell());
            r.pending += msg.price;
            contract.setData(r.toCell());
            reserveGramsOnBalance(msg.price, RESERVE_MODE_INCREASE_BY_ORIGINAL_BALANCE);
            createMessage({dest:naming.validator, value:0, bounce:BounceMode.RichBounceOnlyRootCell,
                body:CheckName {seq:r.seq, payer:in.senderAddress, handle}}).send(SEND_MODE_CARRY_ALL_BALANCE);
        } else if (op == 0x45585021) {
            val seq = Reclaim.fromSlice(in.body).seq;
            val req = r.requests.mustGet(seq,417).load();
            assert (in.senderAddress == req.owner) throw 413;
            assert (blockchain.now() >= req.expires) throw 417;
            reject(mutate r,seq,req,417);
        } else if (op == 0x4e444f4e) {
            val msg = NameVerdict.fromSlice(in.body);
            val entry = r.requests.get(msg.seq);
            if (!entry.isFound) {
                createMessage({dest:msg.payer,value:0,bounce:BounceMode.NoBounce,body:createEmptyCell()})
                    .send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE);
                return;
            }
            var req = entry.loadValue().load();
            var n = req.naming.load();
            assert (!n.approved && n.validator == in.senderAddress && msg.payer == req.owner) throw 413;
            if (blockchain.now() >= req.expires || msg.code != 0) {
                reject(mutate r,msg.seq,req,blockchain.now() >= req.expires ? 417 : msg.code as int);
            } else {
                n.approved = true; req.naming = n.toCell();
                r.requests.set(msg.seq,req.toCell()); contract.setData(r.toCell());
                createMessage({dest:req.validator,value:0,bounce:BounceMode.RichBounceOnlyRootCell,
                    body:Check {seq:msg.seq,payer:req.owner,art:req.art}}).send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE);
            }
        } else if (op == 0x444f4e45) {
            val msg = Verdict.fromSlice(in.body);
            val entry = r.requests.get(msg.seq);
            if (!entry.isFound) {
                // A late reply can only forward its own remaining allowance, never escrow.
                createMessage({dest:msg.payer, value:0, bounce:BounceMode.NoBounce, body:createEmptyCell()})
                    .send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE);
                return;
            }
            val req = entry.loadValue().load();
            val n = req.naming.load();
            assert (n.approved && in.senderAddress == req.validator && msg.payer == req.owner) throw 413;
            val code: int = blockchain.now() >= req.expires ? 417 : msg.code != 0 ? msg.code :
                (r.claims.exists(msg.id) || g.handles.exists(n.handle.hash())) ? 411 : in.valueCoins < grams("0.06") ? 412 : 0;
            if (code != 0) { reject(mutate r,msg.seq,req,code); }
            else {
                r.requests.delete(msg.seq);
                g.handles.set(n.handle.hash(),msg.id); r.governance = g.toCell();
                issue(mutate r, Job {id:msg.id, owner:req.owner, art:req.art},n.handle,req.price,null);
            }
        } else {
            assert (op == 0x52545259) throw 414;
            assert (in.valueCoins >= grams("0.12")) throw 412;
            val msg = Retry.fromSlice(in.body);
            val claim = r.claims.mustGet(msg.id,413);
            assert (!claim.minted && claim.owner == in.senderAddress) throw 413;
            issue(mutate r, Job {id:msg.id, owner:claim.owner, art:msg.art},claim.handle,claim.price,claim.item);
        }
    }
}

get fun get_economics(): (coins, address, coins) {
    val r = Registry.fromCell(contract.getData());
    return (r.governance.load().price, r.treasury, r.revenue);
}

get fun get_policy(): (address, int) {
    val g = Registry.fromCell(contract.getData()).governance.load();
    return (g.admin,g.active);
}
get fun policy_validator(version: uint32): address {
    return Registry.fromCell(contract.getData()).governance.load().validators.mustGet(version);
}
get fun name_policy(): int { return Registry.fromCell(contract.getData()).governance.load().activeName; }
get fun name_validator(version: uint32): address {
    return Registry.fromCell(contract.getData()).governance.load().names.mustGet(version);
}
get fun resolve_handle(handle: cell): int {
    val g = Registry.fromCell(contract.getData()).governance.load();
    val id = g.handles.get(canonicalHandle(handle).hash());
    return id.isFound ? id.loadValue() as int : -1;
}
get fun pending_roles(): (slice, slice) {
    val n = Registry.fromCell(contract.getData()).governance.load().nominees.load();
    return (beginCell().storeAddressOpt(n.admin).endCell().beginParse(),
        beginCell().storeAddressOpt(n.treasury).endCell().beginParse());
}
get fun validation_request(seq: uint64): (address, address, int, int, int) {
    val req = Registry.fromCell(contract.getData()).requests.mustGet(seq,417).load();
    return (req.owner,req.validator,req.version,req.price,req.expires);
}
get fun claim_status(id: uint256): int {
    val r = Registry.fromCell(contract.getData());
    if (!r.claims.exists(id)) { return 0; }
    return r.claims.mustGet(id).minted ? 2 : 1;
}
get fun get_collection_data(): (int, cell, any_address) {
    return (-1, collectionMetadata(), createAddressNone());
}

get fun get_nft_content(index: uint256, individualContent: cell): cell {
    return drawingMetadata(Registry.fromCell(contract.getData()).claims.mustGet(index).handle, individualContent);
}

// Non-sequential collection: iterate registered claims by hash (pending included).
// Start with -1; result -1 means end. claim_status distinguishes pending claims.
get fun next_claim_id(afterId: int): int {
    val claims = Registry.fromCell(contract.getData()).claims;
    val e = afterId == -1 ? claims.findFirst() : claims.findKeyGreater(afterId);
    return e.isFound ? e.getKey() : -1;
}

get fun get_nft_address_by_index(index: uint256): address {
    return item_address(index);
}
get fun item_address(id: uint256): address {
    return Registry.fromCell(contract.getData()).claims.mustGet(id).item;
}
