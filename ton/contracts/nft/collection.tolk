import "messages"
import "validator"
import "metadata"

struct Claim { owner: address; item: address; minted: bool }
struct Registry { itemCode: cell; claims: map<uint256, Claim> }
struct Job { id: uint256; owner: address; art: cell }
struct (0x434f4e54) Continue { job: Cell<Job>; scan: Cell<Scan> }
struct (0x52454a21) Rejected { code: uint32 }

fun issue(job: Job, retry: bool) {
    var r = Registry.fromCell(contract.getData());
    val init: AutoDeployAddress = {stateInit: {code:r.itemCode,
        data: ItemData {id:job.id, collection:contract.getAddress(), owner:job.owner, art:job.art}.toCell()}};
    if (retry) {
        val claim = r.claims.mustGet(job.id, 413);
        assert (!claim.minted && claim.owner == job.owner && init.addressMatches(claim.item)) throw 413;
    } else {
        assert (r.claims.addIfNotExists(job.id, {owner:job.owner, item:init.calculateAddress(), minted:false})) throw 411;
    }
    reserveGramsOnBalance(retry ? 0 : grams("1"), RESERVE_MODE_INCREASE_BY_ORIGINAL_BALANCE);
    createMessage({dest:init, value:grams("0.04"), bounce:BounceMode.Only256BitsOfBody,
        body: Initialize {}}).send(SEND_MODE_PAY_FEES_SEPARATELY);
    createMessage({dest:job.owner, value:0, bounce:BounceMode.NoBounce, body:createEmptyCell()}).send(SEND_MODE_CARRY_ALL_BALANCE);
    contract.setData(r.toCell());
}

fun processBatch(job: Job, mutate scan: Scan, incoming: coins) {
    // Leave room for this batch, item deployment and the price. The incoming
    // allowance travels with the job; never spend another user's escrow.
    assert (incoming >= grams("1.12")) throw 412;
    if (scan.advance()) {
        issue(job,false);
    } else {
        createMessage({dest:contract.getAddress(), value:0, bounce:BounceMode.NoBounce,
            body:Continue {job:job.toCell(), scan:scan.toCell()}}).send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE);
    }
}

fun onInternalMessage(in: InMessage) {
    if (in.body.isEmpty()) { return; }
    val op = in.body.preloadUint(32);
    if (op == 0x41434b21) {
        var r = Registry.fromCell(contract.getData());
        val id = Ack.fromSlice(in.body).id;
        var claim = r.claims.mustGet(id,413);
        assert (claim.item == in.senderAddress) throw 413;
        claim.minted = true;
        r.claims.set(id,claim);
        contract.setData(r.toCell());
        // Return any unused acknowledgment funding as well as the initial excess.
        createMessage({dest:claim.owner, value:0, bounce:BounceMode.NoBounce, body:createEmptyCell()})
            .send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE);
    } else if (op == 0x434f4e54) {
        assert (in.senderAddress == contract.getAddress()) throw 413;
        val cont = Continue.fromSlice(in.body);
        val job = cont.job.load();
        var scan = cont.scan.load();
        try {
            processBatch(job,mutate scan,in.valueCoins);
        } catch (code) {
            // A later invalid record, competing completed claim or insufficient
            // allowance must not strand the unspent mint price in the registry.
            createMessage({dest:job.owner, value:0, bounce:BounceMode.NoBounce,
                body:Rejected {code}}).send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE);
        }
    } else {
        val retry = op == 0x52545259;
        assert (retry || op == 0x4d494e54) throw 414;
        assert (in.valueCoins >= (retry ? grams("0.12") : grams("1.12"))) throw 412;
        val art = retry ? Retry.fromSlice(in.body).art : Mint.fromSlice(in.body).art;
        val id = checkChain(art);
        val job = Job {id, owner:in.senderAddress, art};
        if (retry) {
            // The pending record already verified these bytes and this item address.
            issue(job,true);
        } else {
            assert (!Registry.fromCell(contract.getData()).claims.exists(id)) throw 411;
            var scan = startScan(art);
            processBatch(job,mutate scan,in.valueCoins);
        }
    }
}

get fun scratch_id(art: cell): uint256 { return validateVma(art); }
get fun claim_status(id: uint256): int {
    val r = Registry.fromCell(contract.getData());
    if (!r.claims.exists(id)) { return 0; }
    return r.claims.mustGet(id).minted ? 2 : 1;
}
get fun get_collection_data(): (int, cell, any_address) {
    return (-1, collectionMetadata(), createAddressNone());
}

get fun get_nft_content(index: uint256, individualContent: cell): cell {
    return drawingMetadata(index, individualContent);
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
