import "messages"
import "validation-messages"
import "metadata"
import "names"
import "validator"

const PROTOCOL = 2
const COLLECTION_STORAGE = grams("0.01")

struct Config {
    admin: address
    treasury: address
    revision: uint64
    mintFee: coins
    placementFee: coins
    saleBps: uint16
    mintPaused: bool
    offersPaused: bool
    nominee: Cell<Nominee>?
}
struct Nominee { successor: address }
struct Pending {
    names: map<uint256, uint256>
    requests: map<uint64, Cell<Request>>
}
struct Registry {
    validator: address
    template: cell
    config: Cell<Config>
    claims: map<uint256, Cell<Claim>>
    pending: Cell<Pending>
    seq: uint64
    escrow: coins
}
struct Request {
    payer: address
    treasury: address
    validator: address
    fee: coins
    expires: uint32
    name: cell
    art: cell
    template: cell
}
struct Claim { owner: address; item: address; treasury: address; fee: coins; minted: bool; name: cell }
struct (0x52454a32) Rejected { code: uint32 }

fun release(mutate r: Registry, fee: coins, dest: address, code: int, incoming: coins) {
    r.escrow -= fee;
    contract.setData(r.toCell());
    val before = contract.getOriginalBalance() - incoming;
    assert (before >= r.escrow + fee) throw 412;
    reserveGramsOnBalance(before - fee, RESERVE_MODE_EXACT_AMOUNT);
    if (code != 0) {
        createMessage({dest, value:fee, bounce:BounceMode.NoBounce, body:Rejected {code:code as uint32}})
            .send(SEND_MODE_PAY_FEES_SEPARATELY);
    } else {
        pay(dest, fee);
    }
}
fun reject(mutate r: Registry, mutate p: Pending, seq: uint64, req: Request, code: int, incoming: coins) {
    p.requests.delete(seq);
    r.pending = p.toCell();
    release(mutate r, req.fee, req.payer, code, incoming);
    change(req.payer);
}

fun onBouncedMessage(in: InMessageBounced) {
    if (in.bouncedBody.preloadUint(32) != 0xfffffffe) { return; }
    var body = RichBounceBody.fromSlice(in.bouncedBody).originalBody.beginParse();
    val op = body.preloadUint(32);
    if (op == 0x46574432) {
        // Only the returned message value is refunded; no balance is held by the collection.
        returnMessageFunds(FundOffer.fromSlice(body).buyer);
        return;
    }
    var r = Registry.fromCell(contract.getData());
    var p = r.pending.load();
    if (op == 0x43484b21) {
        // RichBounceOnlyRootCell drops refs, including the drawing.
        body.skipBits(32);
        val seq = body.loadUint(64);
        val payer = body.loadAddress();
        val e = p.requests.get(seq);
        if (e.isFound) {
            val req = e.loadValue().load();
            assert (in.senderAddress == req.validator && req.payer == payer) throw 413;
            reject(mutate r, mutate p, seq, req, 415, in.valueCoins);
        } else {
            returnMessageFunds(payer);
        }
    } else if (op == 0x494e4932) {
        val id = Initialize.fromSlice(body).id;
        val claim = r.claims.mustGet(id,417).load();
        assert (claim.item == in.senderAddress && !claim.minted) throw 413;
        r.claims.delete(id);
        p.names.delete(canonicalHandle(claim.name).hash());
        r.pending = p.toCell();
        release(mutate r, claim.fee, claim.owner, 415, in.valueCoins);
        change(claim.owner);
    }
}

fun onInternalMessage(in: InMessage) {
    if (in.body.isEmpty()) { return; }
    var r = Registry.fromCell(contract.getData());
    var g = r.config.load();
    val op = in.body.preloadUint(32);
    if (op == 0x56414c32) {
        assert (in.senderAddress == g.admin) throw 413;
        val next = SetValidator.fromSlice(in.body).validator;
        assert (next.getWorkchain() == BASECHAIN && next != contract.getAddress()) throw 416;
        // New on-chain requests take the new validator. Fees and quotes are unchanged.
        r.validator = next;
        contract.setData(r.toCell());
        return;
    }
    if (op == 0x43464732 || op == 0x544d5032 || op == 0x41444d2b || op == 0x41444d21) {
        if (op == 0x41444d21) {
            assert (g.nominee != null && g.nominee!.load().successor == in.senderAddress) throw 413;
            g.admin = in.senderAddress;
            g.nominee = null;
        } else {
            assert (in.senderAddress == g.admin) throw 413;
            if (op == 0x43464732) {
                val msg = SetConfig.fromSlice(in.body);
                assert (msg.saleBps <= 10000 && msg.treasury.getWorkchain() == BASECHAIN &&
                    msg.treasury != contract.getAddress()) throw 416;
                g.mintFee = msg.mintFee; g.placementFee = msg.placementFee; g.saleBps = msg.saleBps;
                g.treasury = msg.treasury; g.mintPaused = msg.mintPaused; g.offersPaused = msg.offersPaused;
                g.revision += 1;
            } else if (op == 0x544d5032) {
                r.template = SetItemTemplate.fromSlice(in.body).code;
                g.revision += 1;
            } else {
                val successor = NominateAdmin.fromSlice(in.body).successor;
                assert (successor.getWorkchain() == BASECHAIN && successor != contract.getAddress()) throw 416;
                g.nominee = Nominee {successor}.toCell();
            }
        }
        r.config = g.toCell();
        contract.setData(r.toCell());
        return;
    }
    if (op == 0x4f464632) {
        val msg = PlaceOffer.fromSlice(in.body);
        assert (!g.offersPaused && msg.revision == g.revision && msg.price > 0) throw 416;
        assert (in.valueCoins >= msg.price + g.placementFee + OFFER_ALLOWANCE) throw 412;
        val claim = r.claims.mustGet(msg.id,417).load();
        assert (claim.minted) throw 417;
        reserveGramsOnBalance(0, RESERVE_MODE_INCREASE_BY_ORIGINAL_BALANCE);
        createMessage({dest:claim.item, value:0, bounce:BounceMode.RichBounceOnlyRootCell,
            body:FundOffer {nonce:msg.nonce, epoch:msg.epoch, buyer:in.senderAddress, treasury:g.treasury,
                price:msg.price, fee:g.placementFee, saleBps:g.saleBps}}).send(SEND_MODE_CARRY_ALL_BALANCE);
        return;
    }
    if (op == 0x41434b21) {
        val id = Ack.fromSlice(in.body).id;
        var claim = r.claims.mustGet(id,417).load();
        assert (claim.item == in.senderAddress) throw 413;
        if (claim.minted) {
            returnMessageFunds(claim.owner);
        } else {
            claim.minted = true;
            r.claims.set(id, claim.toCell());
            release(mutate r, claim.fee, claim.treasury, 0, in.valueCoins);
            change(claim.owner);
        }
        return;
    }
    if (op == 0x52545232) {
        val msg = RetryAck.fromSlice(in.body);
        val claim = r.claims.mustGet(msg.id,417).load();
        assert (!claim.minted && claim.owner == in.senderAddress && in.valueCoins >= ACTION_ALLOWANCE) throw 413;
        // No StateInit: retrying acknowledgment must not resurrect a failed mint.
        createMessage({dest:claim.item,value:0,bounce:BounceMode.Only256BitsOfBody,body:msg})
            .send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE);
        return;
    }

    var p = r.pending.load();
    if (op == 0x4d4e5432) {
        val msg = Mint.fromSlice(in.body);
        assert (!g.mintPaused && msg.revision == g.revision) throw 416;
        assert (in.valueCoins >= g.mintFee + MINT_ALLOWANCE) throw 412;
        val name = canonicalHandle(msg.handle);
        assert (!p.names.exists(name.hash())) throw 411;
        // Bound stored and forwarded data before asking the service to parse it.
        val (_, bits, _, fits) = msg.art.calculateSize(MAX_CELLS);
        assert (fits && bits! <= MAX_BYTES * 8) throw BAD_VMA;
        r.seq += 1;
        p.requests.set(r.seq, Request {payer:in.senderAddress, treasury:g.treasury, validator:r.validator, fee:g.mintFee,
            expires:blockchain.now()+3600, name:msg.handle, art:msg.art, template:r.template}.toCell());
        r.pending = p.toCell(); r.escrow += g.mintFee;
        contract.setData(r.toCell());
        reserveGramsOnBalance(g.mintFee + COLLECTION_STORAGE, RESERVE_MODE_INCREASE_BY_ORIGINAL_BALANCE);
        createMessage({dest:r.validator, value:0, bounce:BounceMode.RichBounceOnlyRootCell,
            body:Check {seq:r.seq, payer:in.senderAddress, art:msg.art}}).send(SEND_MODE_CARRY_ALL_BALANCE);
    } else if (op == 0x45585021) {
        val seq = Reclaim.fromSlice(in.body).seq;
        val req = p.requests.mustGet(seq,417).load();
        assert (req.payer == in.senderAddress && blockchain.now() >= req.expires && in.valueCoins >= ACTION_ALLOWANCE) throw 413;
        reject(mutate r, mutate p, seq, req, 417, in.valueCoins);
    } else {
        assert (op == 0x444f4e45) throw 413;
        val msg = Verdict.fromSlice(in.body);
        val e = p.requests.get(msg.seq);
        // A late reply can only return its own allowance, not a held mint fee.
        if (!e.isFound) { returnMessageFunds(msg.payer); return; }
        val req = e.loadValue().load();
        assert (in.senderAddress == req.validator && req.payer == msg.payer) throw 413;
        val name = canonicalHandle(req.name).hash();
        val error: int = blockchain.now() >= req.expires ? 417 : msg.code != 0 ? msg.code :
            (r.claims.exists(msg.id) || p.names.exists(name)) ? 411 : in.valueCoins < grams("0.09") ? 412 : 0;
        if (error != 0) {
            reject(mutate r, mutate p, msg.seq, req, error, in.valueCoins);
            return;
        }
        val init: AutoDeployAddress = {stateInit:{code:req.template, data:ItemData {id:msg.id,
            collection:contract.getAddress(), owner:req.payer, active:false, epoch:0, escrow:0,
            handle:req.name, art:req.art, offers:[], lastSale:null}.toCell()}};
        r.claims.set(msg.id, Claim {owner:req.payer, item:init.calculateAddress(), treasury:req.treasury,
            fee:req.fee, minted:false, name:req.name}.toCell());
        p.requests.delete(msg.seq);
        p.names.set(name,msg.id);
        r.pending = p.toCell();
        contract.setData(r.toCell());
        reserveGramsOnBalance(0, RESERVE_MODE_INCREASE_BY_ORIGINAL_BALANCE);
        createMessage({dest:init, value:ITEM_STORAGE + grams("0.03"), bounce:BounceMode.RichBounceOnlyRootCell,
            body:Initialize {id:msg.id}}).send(SEND_MODE_PAY_FEES_SEPARATELY);
        change(req.payer);
    }
}

get fun get_protocol(): int { return PROTOCOL; }
get fun get_config(): (int, address, address, coins, coins, int, int, int) {
    val g = Registry.fromCell(contract.getData()).config.load();
    return (g.revision, g.admin, g.treasury, g.mintFee, g.placementFee, g.saleBps, g.mintPaused ? 1 : 0, g.offersPaused ? 1 : 0);
}
get fun get_validator(): address { return Registry.fromCell(contract.getData()).validator; }
get fun get_mint_request(seq: uint64): (address, coins, int, address) {
    val req = Registry.fromCell(contract.getData()).pending.load().requests.mustGet(seq,417).load();
    return (req.payer, req.fee, req.expires, req.validator);
}
get fun item_template_hash(): uint256 { return Registry.fromCell(contract.getData()).template.hash(); }
get fun resolve_handle(handle: cell): int {
    val e = Registry.fromCell(contract.getData()).pending.load().names.get(canonicalHandle(handle).hash());
    return e.isFound ? e.loadValue() as int : -1;
}
get fun claim_status(id: uint256): int {
    val e = Registry.fromCell(contract.getData()).claims.get(id);
    return !e.isFound ? 0 : e.loadValue().load().minted ? 2 : 1;
}
get fun get_collection_data(): (int, cell, any_address) { return (-1, collectionMetadata(), createAddressNone()); }
get fun get_nft_content(index: uint256, individualContent: cell): cell {
    return drawingMetadata(Registry.fromCell(contract.getData()).claims.mustGet(index).load().name, individualContent);
}
get fun next_claim_id(afterId: int): int {
    val claims = Registry.fromCell(contract.getData()).claims;
    val e = afterId == -1 ? claims.findFirst() : claims.findKeyGreater(afterId);
    return e.isFound ? e.getKey() : -1;
}
get fun get_nft_address_by_index(index: uint256): address {
    return Registry.fromCell(contract.getData()).claims.mustGet(index).load().item;
}
