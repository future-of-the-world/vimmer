import "messages"
import "validator"

struct Claim { owner: address; item: address; minted: bool }
struct Registry { itemCode: cell; claims: map<uint256, Claim> }

fun onInternalMessage(in: InMessage) {
    if (in.body.isEmpty()) { return; } // sandbox deployment/top-up
    var r = Registry.fromCell(contract.getData());
    val op = in.body.preloadUint(32);
    if (op == 0x41434b21) {
        val id = Ack.fromSlice(in.body).id;
        var claim = r.claims.mustGet(id, 413);
        assert (claim.item == in.senderAddress) throw 413;
        claim.minted = true;
        r.claims.set(id, claim);
    } else {
        val retry = op == 0x52545259;
        assert (retry || op == 0x4d494e54) throw 414;
        // One Gram mint price; separate sandbox-only gas/deployment allowance.
        assert (in.valueCoins >= (retry ? grams("0.12") : grams("1.12"))) throw 412;
        val art = retry ? Retry.fromSlice(in.body).art : Mint.fromSlice(in.body).art;
        val id = validateVma(art);
        val owner = in.senderAddress;
        val init: AutoDeployAddress = {stateInit: {
            code: r.itemCode,
            data: ItemData {id, collection: contract.getAddress(), owner, art}.toCell()
        }};
        if (retry) {
            // Retry the same deployment if delivery or acknowledgment failed.
            // Never release the ID on a bounce, or charge the mint price again.
            val claim = r.claims.mustGet(id, 413);
            assert (!claim.minted && claim.owner == owner && init.addressMatches(claim.item)) throw 413;
        } else {
            assert (r.claims.addIfNotExists(id, {owner, item: init.calculateAddress(), minted: false})) throw 411;
        }
        // Keep the mint price, not the entire gas allowance. Preserve the old
        // registry balance so callers cannot use refunds to draw on other mints.
        reserveGramsOnBalance(retry ? 0 : grams("1"), RESERVE_MODE_INCREASE_BY_ORIGINAL_BALANCE);
        createMessage({dest: init, value: grams("0.04"), bounce: BounceMode.Only256BitsOfBody,
            body: Initialize {}}).send(SEND_MODE_PAY_FEES_SEPARATELY);
        createMessage({dest: owner, value: 0, bounce: BounceMode.NoBounce, body: createEmptyCell()})
            .send(SEND_MODE_CARRY_ALL_BALANCE);
    }
    contract.setData(r.toCell());
}

get fun scratch_id(art: cell): uint256 { return validateVma(art); }
get fun claim_status(id: uint256): int {
    val r = Registry.fromCell(contract.getData());
    if (!r.claims.exists(id)) { return 0; }
    return r.claims.mustGet(id).minted ? 2 : 1;
}
get fun item_address(id: uint256): address {
    return Registry.fromCell(contract.getData()).claims.mustGet(id).item;
}
